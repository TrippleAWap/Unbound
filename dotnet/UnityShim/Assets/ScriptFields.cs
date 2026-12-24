using System.Collections;
using System.Collections.Concurrent;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using UnityEngine;
using UnityEngine.Serialization;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>Moves values between a script's fields and its YAML by Unity's rules of what is saved.</summary>
internal static class ScriptFields
{
    private const BindingFlags Declared =
        BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
    /// <summary>How deep Unity follows classes that contain themselves.</summary>
    private const int MaxDepth = 10;
    private const string ManagedReferences = "references";
    public const string ManagedId = "rid";
    public const int FirstManagedId = 1;

    private sealed record Field(FieldInfo Info, string[] OldNames, bool IsManagedReference)
    {
        public string Name => Info.Name;
        public Type Type => Info.FieldType;
    }

    private static readonly ConcurrentDictionary<Type, Field[]> FieldsByType = new();
    /// <summary>Fields as they were read, to tell which scripts a tool changed.</summary>
    private static readonly ConditionalWeakTable<Object, string> Originals = [];

    public static void Read(Object target)
    {
        new Pass(target).ReadObject(target, target.Node, 0);
        Originals.AddOrUpdate(target, Fingerprint(new Pass(target).WriteAll()));
    }

    public static bool Write(Object target)
    {
        var fields = new Pass(target).WriteAll();
        var fingerprint = Fingerprint(fields);
        if (Originals.TryGetValue(target, out var original) && original == fingerprint)
            return false;
        foreach (var (name, value) in fields.Entries)
            target.Node.Set(name, value);
        Originals.AddOrUpdate(target, fingerprint);
        return true;
    }

    /// <summary>The object's YAML with its fields as they are now, also those the file didn't have.</summary>
    public static YamlNode Snapshot(Object target)
    {
        var node = target.Node.Clone();
        foreach (var (name, value) in new Pass(target).WriteAll().Entries)
            node.Set(name, value);
        return node;
    }

    /// <summary>What fields marked with SerializeReference hold, in the order <see cref="Snapshot"/> numbers them.</summary>
    public static IReadOnlyList<object> ManagedObjects(Object target)
    {
        var pass = new Pass(target);
        pass.WriteAll();
        return pass.Written;
    }

    /// <summary>What a saved field called <paramref name="name"/> holds, or what a list does.</summary>
    public static Type? TypeOfField(Type owner, string name) => Array.Find(FieldsOf(owner), f => f.Name == name)?.Type;
    public static Type? TypeOfItems(Type list) => ElementOf(list);

    private static string Fingerprint(YamlNode node)
    {
        var text = new StringBuilder();
        Describe(node, text);
        return text.ToString();
    }

    private static void Describe(YamlNode node, StringBuilder text)
    {
        if (node.Target is Object target)
            text.Append('#').Append(target.GetInstanceID());
        else if (node.Kind == YamlKind.Scalar)
            text.Append(node.Text.Length).Append(':').Append(node.Text);
        else if (node.IsUnread)
            text.Append(Encoding.UTF8.GetString(node.UnreadText));
        else if (node.Kind == YamlKind.Sequence)
        {
            text.Append('[');
            foreach (var item in node.Items)
                Describe(item, text);
            text.Append(']');
        }
        else
        {
            text.Append('{');
            foreach (var (key, value) in node.Entries)
            {
                text.Append(key).Append('=');
                Describe(value, text);
            }
            text.Append('}');
        }
    }

    public static IEnumerable<FieldInfo> SavedFields(Type type) => FieldsOf(type).Select(f => f.Info);

    private static Field[] FieldsOf(Type type) => FieldsByType.GetOrAdd(type, static t =>
    {
        var chain = new Stack<Type>();
        for (var c = t; c is not null && !IsUnityBase(c); c = c.BaseType)
            chain.Push(c);
        return chain.SelectMany(c => c.GetFields(Declared)).Where(IsSaved).Select(f => new Field(
            f,
            f.GetCustomAttributes<FormerlySerializedAsAttribute>().Select(a => a.oldName).ToArray(),
            f.IsDefined(typeof(SerializeReference))
        )).ToArray();
    });

    private static bool IsUnityBase(Type type) =>
        type == typeof(object) || type == typeof(ValueType)
        || type == typeof(MonoBehaviour) || type == typeof(ScriptableObject);

    private static bool IsSaved(FieldInfo field) =>
        !field.IsInitOnly && !field.IsNotSerialized
        && (field.IsPublic || field.IsDefined(typeof(SerializeField)) || field.IsDefined(typeof(SerializeReference)))
        && (field.IsDefined(typeof(SerializeReference)) || IsSavedType(field.FieldType, isElement: false));

    private static bool IsSavedType(Type type, bool isElement)
    {
        if (ElementOf(type) is { } element)
            return !isElement && IsSavedType(element, isElement: true);
        if (type.IsPrimitive || type.IsEnum || type == typeof(string) || typeof(Object).IsAssignableFrom(type))
            return true;
        if (type.IsAbstract || type.IsInterface || typeof(Delegate).IsAssignableFrom(type))
            return false;
        return IsUnityValue(type) || type.IsSerializable && type.Namespace?.StartsWith("System", StringComparison.Ordinal) != true;
    }

    private static bool IsUnityValue(Type type) =>
        type == typeof(Vector2) || type == typeof(Vector3) || type == typeof(Vector4) || type == typeof(Quaternion)
        || type == typeof(Color) || type == typeof(Color32) || type == typeof(Bounds) || type == typeof(Rect)
        || type == typeof(LayerMask) || type == typeof(AnimationCurve) || type == typeof(Gradient)
        || type == typeof(Matrix4x4) || type == typeof(Vector2Int) || type == typeof(Vector3Int);

    private static Type? ElementOf(Type type)
    {
        if (type.IsArray)
            return type.GetArrayRank() == 1 ? type.GetElementType() : null;
        return type.IsGenericType && type.GetGenericTypeDefinition() == typeof(List<>) ? type.GenericTypeArguments[0] : null;
    }

    private static object? New(Type type)
    {
        if (type == typeof(string))
            return "";
        if (ElementOf(type) is { } element)
            return type.IsArray ? Array.CreateInstance(element, 0) : Activator.CreateInstance(type);
        if (typeof(Object).IsAssignableFrom(type) || type.IsAbstract)
            return null;
        return type.IsValueType || type.GetConstructor(Declared, []) is not null
            ? Activator.CreateInstance(type, nonPublic: true)
            : RuntimeHelpers.GetUninitializedObject(type);
    }

    /// <summary>One read or write of one script.</summary>
    private sealed class Pass(Object owner)
    {
        private readonly Dictionary<long, object?> managed = [];
        private readonly Dictionary<object, long> managedIds = new(ReferenceEqualityComparer.Instance);
        private readonly List<object> written = [];
        public IReadOnlyList<object> Written => written;

        public void ReadObject(object target, YamlNode node, int depth)
        {
            foreach (var field in FieldsOf(target.GetType()))
            {
                var saved = node.Find(field.Name)
                    ?? field.OldNames.Select(node.Find).FirstOrDefault(n => n is not null);
                if (saved is null)
                {
                    FillIfNull(target, field, depth);
                    continue;
                }
                var value = field.IsManagedReference
                    ? ReadManaged(field.Type, saved, depth)
                    : ReadValue(field.Type, saved, depth);
                field.Info.SetValue(target, value);
            }
            (target as ISerializationCallbackReceiver)?.OnAfterDeserialize();
        }

        /// <summary>Unity leaves no text, list or plain object null, also when an older file lacks it.</summary>
        private void FillIfNull(object target, Field field, int depth)
        {
            if (!field.IsManagedReference && field.Info.GetValue(target) is null)
                field.Info.SetValue(target, ReadValue(field.Type, YamlNode.Map(), depth));
        }

        private object? ReadManaged(Type type, YamlNode node, int depth)
        {
            if (ElementOf(type) is { } element)
                return Collect(type, element, node.Kind == YamlKind.Sequence ? node.Items : [], n => ReadManaged(element, n, depth));
            var id = node.Find(ManagedId)?.AsLong() ?? node.Long("id", -2);
            if (id < 0)
                return null;
            if (managed.TryGetValue(id, out var known))
                return known;
            var entry = owner.Node.FindPath($"{ManagedReferences}.RefIds")?.Items.Find(r => r.Long(ManagedId) == id);
            var made = entry?.Find("type") is { } name ? FindManagedType(name) : null;
            if (made is null)
                return null;
            var value = New(made);
            managed[id] = value;
            if (value is not null && entry!.Find("data") is { Kind: YamlKind.Map } fields)
                ReadObject(value, fields, depth + 1);
            return value;
        }

        private static Type? FindManagedType(YamlNode name)
        {
            var (space, nested) = (name.String("ns"), name.String("class").Replace('/', '+'));
            var full = space.Length == 0 ? nested : $"{space}.{nested}";
            return AppDomain.CurrentDomain.GetAssemblies()
                .Where(a => a.GetName().Name == name.String("asm"))
                .Select(a => a.GetType(full))
                .FirstOrDefault(t => t is not null);
        }

        private object? ReadValue(Type type, YamlNode node, int depth)
        {
            if (typeof(Object).IsAssignableFrom(type))
            {
                var target = owner.Resolve(node, type);
                return type.IsInstanceOfType(target) ? target : null;
            }
            if (ElementOf(type) is { } element)
                return Collect(type, element, ItemsOf(node, element), n => ReadValue(element, n, depth));
            if (type.IsEnum)
                return Enum.ToObject(type, node.AsLong());
            if (type.IsPrimitive)
                return ReadPrimitive(type, node);
            if (type == typeof(string))
                return node.Kind == YamlKind.Scalar ? node.Text : "";
            if (node.Kind != YamlKind.Map)
                return New(type);
            if (IsUnityValue(type))
                return ReadUnityValue(type, node);
            var made = New(type);
            if (made is not null && depth < MaxDepth)
                ReadObject(made, node, depth + 1);
            return made;
        }

        private static object Collect(Type type, Type element, List<YamlNode> nodes, Func<YamlNode, object?> read)
        {
            var values = type.IsArray ? Array.CreateInstance(element, nodes.Count) : (IList)Activator.CreateInstance(type)!;
            for (var i = 0; i < nodes.Count; i++)
                if (type.IsArray)
                    values[i] = read(nodes[i]);
                else
                    values.Add(read(nodes[i]));
            return values;
        }

        /// <summary>Lists of whole numbers are written as the hex digits of their bytes.</summary>
        private static List<YamlNode> ItemsOf(YamlNode node, Type element)
        {
            if (node.Kind == YamlKind.Sequence)
                return node.Items;
            var size = SizeInHex(element);
            if (node.Kind != YamlKind.Scalar || size == 0 || node.Text.Length % (size * 2) != 0)
                return [];
            var bytes = Convert.FromHexString(node.Text);
            var items = new List<YamlNode>(bytes.Length / size);
            for (var at = 0; at < bytes.Length; at += size)
            {
                long value = 0;
                for (var i = size - 1; i >= 0; i--)
                    value = value << 8 | bytes[at + i];
                items.Add(YamlNode.Scalar(size == 4 ? (int)value : value));
            }
            return items;
        }

        private static int SizeInHex(Type element)
        {
            if (element.IsEnum)
                return SizeInHex(Enum.GetUnderlyingType(element));
            return Type.GetTypeCode(element) switch
            {
                TypeCode.Boolean or TypeCode.Byte or TypeCode.SByte => 1,
                TypeCode.Int16 or TypeCode.UInt16 or TypeCode.Char => 2,
                TypeCode.Int32 or TypeCode.UInt32 => 4,
                TypeCode.Int64 or TypeCode.UInt64 => 8,
                _ => 0,
            };
        }

        private static object ReadPrimitive(Type type, YamlNode node) => Type.GetTypeCode(type) switch
        {
            TypeCode.Boolean => node.AsLong() != 0,
            TypeCode.Single => node.AsFloat(),
            TypeCode.Double => double.TryParse(node.Text, System.Globalization.CultureInfo.InvariantCulture, out var d) ? d : 0,
            TypeCode.Byte => unchecked((byte)node.AsLong()),
            TypeCode.SByte => unchecked((sbyte)node.AsLong()),
            TypeCode.Int16 => unchecked((short)node.AsLong()),
            TypeCode.UInt16 => unchecked((ushort)node.AsLong()),
            TypeCode.Char => unchecked((char)node.AsLong()),
            TypeCode.Int32 => unchecked((int)node.AsLong()),
            TypeCode.UInt32 => unchecked((uint)node.AsLong()),
            TypeCode.UInt64 => unchecked((ulong)node.AsLong()),
            _ => node.AsLong(),
        };

        private static object ReadUnityValue(Type type, YamlNode node)
        {
            if (type == typeof(Vector2))
                return YamlValues.Vector2(node);
            if (type == typeof(Vector3))
                return YamlValues.Vector3(node);
            if (type == typeof(Vector4))
                return YamlValues.Vector4(node);
            if (type == typeof(Quaternion))
                return YamlValues.Quaternion(node);
            if (type == typeof(Color))
                return YamlValues.Color(node);
            if (type == typeof(Color32))
                return Unpack((uint)node.Long("rgba"));
            if (type == typeof(Bounds))
                return YamlValues.Bounds(node);
            if (type == typeof(Rect))
                return new Rect(node.Float("x"), node.Float("y"), node.Float("width"), node.Float("height"));
            if (type == typeof(LayerMask))
                return (LayerMask)node.Int("m_Bits");
            if (type == typeof(Vector2Int))
                return new Vector2Int(node.Int("x"), node.Int("y"));
            if (type == typeof(Vector3Int))
                return new Vector3Int(node.Int("x"), node.Int("y"), node.Int("z"));
            if (type == typeof(AnimationCurve))
                return AnimationCurve.FromYaml(node);
            if (type == typeof(Gradient))
                return new Gradient { Node = node };
            var matrix = new Matrix4x4();
            for (var i = 0; i < 16; i++)
                matrix[i / 4, i % 4] = node.Float($"e{i / 4}{i % 4}");
            return matrix;
        }

        private static Color32 Unpack(uint rgba) =>
            new((byte)rgba, (byte)(rgba >> 8), (byte)(rgba >> 16), (byte)(rgba >> 24));

        public YamlNode WriteAll()
        {
            var map = YamlNode.Map();
            WriteObject(owner, owner.Node, map, 0);
            // Writing one managed object may turn up more.
            var entries = YamlNode.Sequence();
            for (var i = 0; i < written.Count; i++)
                entries.Items.Add(ManagedEntry(written[i]));
            if (written.Count > 0)
            {
                var references = map.MapAt(ManagedReferences);
                references.Add("version", YamlNode.Scalar(2));
                references.Add("RefIds", entries);
            }
            return map;
        }

        private YamlNode ManagedEntry(object value)
        {
            var type = value.GetType();
            var name = YamlNode.Map(isInline: true);
            var full = type.FullName ?? type.Name;
            var outer = type.Namespace is { Length: > 0 } space ? full[(space.Length + 1)..] : full;
            name.Add("class", YamlNode.Scalar(outer.Replace('+', '/')));
            name.Add("ns", YamlNode.Scalar(type.Namespace ?? ""));
            name.Add("asm", YamlNode.Scalar(type.Assembly.GetName().Name ?? ""));
            var data = YamlNode.Map();
            WriteObject(value, null, data, 1);
            var entry = YamlNode.Map();
            entry.Add(ManagedId, YamlNode.Scalar(managedIds[value]));
            entry.Add("type", name);
            entry.Add("data", data);
            return entry;
        }

        private void WriteObject(object source, YamlNode? before, YamlNode into, int depth)
        {
            (source as ISerializationCallbackReceiver)?.OnBeforeSerialize();
            foreach (var field in FieldsOf(source.GetType()))
            {
                var value = field.Info.GetValue(source);
                into.Add(field.Name, field.IsManagedReference
                    ? WriteManaged(field.Type, value)
                    : WriteValue(field.Type, value, before?.Find(field.Name), depth));
            }
        }

        private YamlNode WriteManaged(Type type, object? value)
        {
            if (ElementOf(type) is { } element)
            {
                var items = YamlNode.Sequence();
                foreach (var item in value as IEnumerable ?? Array.Empty<object>())
                    items.Items.Add(WriteManaged(element, item));
                return items;
            }
            var reference = YamlNode.Map(isInline: true);
            reference.Add(ManagedId, YamlNode.Scalar(value is null ? -2 : IdOf(value)));
            return reference;
        }

        private long IdOf(object value)
        {
            if (managedIds.TryGetValue(value, out var id))
                return id;
            written.Add(value);
            return managedIds[value] = written.Count - 1 + FirstManagedId;
        }

        private YamlNode WriteValue(Type type, object? value, YamlNode? before, int depth)
        {
            if (typeof(Object).IsAssignableFrom(type))
            {
                var target = value as Object;
                var isLost = target == null && before?.Find("fileID") is { } id && id.AsLong() != 0 && before.Target is null;
                return isLost ? before!.Clone() : YamlNode.Reference(target == null ? null : target);
            }
            if (ElementOf(type) is { } element)
                return WriteList(element, value as IList, before, depth);
            value ??= New(type);
            if (type == typeof(string))
                return YamlNode.Scalar((string)value!);
            if (type.IsEnum || type.IsPrimitive)
                return WritePrimitive(value!);
            if (IsUnityValue(type))
                return WriteUnityValue(value!);
            var map = YamlNode.Map();
            if (value is not null && depth < MaxDepth)
                WriteObject(value, before, map, depth + 1);
            return map;
        }

        private YamlNode WriteList(Type element, IList? values, YamlNode? before, int depth)
        {
            var size = SizeInHex(element);
            if (size > 0)
                return WriteHex(values, size);
            var items = YamlNode.Sequence();
            var old = before?.Kind == YamlKind.Sequence ? before.Items : [];
            for (var i = 0; i < (values?.Count ?? 0); i++)
                items.Items.Add(WriteValue(element, values![i], i < old.Count ? old[i] : null, depth));
            return items;
        }

        private static YamlNode WriteHex(IList? values, int size)
        {
            var hex = new StringBuilder((values?.Count ?? 0) * size * 2);
            foreach (var item in values ?? Array.Empty<object>())
            {
                var value = AsLong(item!);
                for (var i = 0; i < size; i++, value >>= 8)
                    hex.Append((value & 0xff).ToString("x2"));
            }
            return YamlNode.Scalar(hex.ToString());
        }

        private static long AsLong(object value) => value switch
        {
            bool b => b ? 1 : 0,
            char c => c,
            ulong u => unchecked((long)u),
            Enum e when Enum.GetUnderlyingType(e.GetType()) == typeof(ulong) => unchecked((long)Convert.ToUInt64(e)),
            _ => Convert.ToInt64(value),
        };

        private static YamlNode WritePrimitive(object value) => value switch
        {
            float f => YamlNode.Scalar(f),
            double d => YamlNode.Scalar(d.ToString("R", System.Globalization.CultureInfo.InvariantCulture)),
            ulong u => YamlNode.Scalar(u.ToString()),
            _ => YamlNode.Scalar(AsLong(value)),
        };

        private static YamlNode WriteUnityValue(object value)
        {
            switch (value)
            {
                case Vector2 v:
                    return YamlValues.Of(v);
                case Vector3 v:
                    return YamlValues.Of(v);
                case Vector4 v:
                    return YamlValues.Of(v);
                case Quaternion q:
                    return YamlValues.Of(q);
                case Color c:
                    return YamlValues.Of(c);
                case Bounds b:
                    return YamlValues.Of(b);
                case AnimationCurve curve:
                    return curve.ToYaml();
                case Gradient gradient:
                    return gradient.Node.Clone();
                case Rect r:
                    var rect = YamlNode.Map();
                    rect.Add("serializedVersion", YamlNode.Scalar(2));
                    foreach (var (name, part) in new[] { ("x", r.x), ("y", r.y), ("width", r.width), ("height", r.height) })
                        rect.Add(name, YamlNode.Scalar(part));
                    return rect;
                case Color32 c:
                    var packed = YamlNode.Map();
                    packed.Add("serializedVersion", YamlNode.Scalar(2));
                    packed.Add("rgba", YamlNode.Scalar((uint)(c.r | c.g << 8 | c.b << 16 | c.a << 24)));
                    return packed;
                case LayerMask mask:
                    var bits = YamlNode.Map();
                    bits.Add("serializedVersion", YamlNode.Scalar(2));
                    bits.Add("m_Bits", YamlNode.Scalar((uint)mask.value));
                    return bits;
                case Vector2Int v:
                    return YamlNode.Vector(("x", v.x), ("y", v.y));
                case Vector3Int v:
                    return YamlNode.Vector(("x", v.x), ("y", v.y), ("z", v.z));
                case Matrix4x4 m:
                    var matrix = YamlNode.Map();
                    for (var i = 0; i < 16; i++)
                        matrix.Add($"e{i / 4}{i % 4}", YamlNode.Scalar(m[i / 4, i % 4]));
                    return matrix;
                default:
                    throw new NotSupportedException($"writing a {value.GetType()}");
            }
        }
    }
}
