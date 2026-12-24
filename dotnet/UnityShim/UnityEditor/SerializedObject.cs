using System.Collections;
using UnityEngine;
using UnityShim.Assets;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityEditor;

public enum SerializedPropertyType
{
    Generic = -1, Integer, Boolean, Float, String, Color, ObjectReference, LayerMask, Enum, Vector2, Vector3, Vector4,
    Rect, ArraySize, Character, AnimationCurve, Bounds, Gradient, Quaternion, ExposedReference, FixedBufferSize,
    Vector2Int, Vector3Int, RectInt, BoundsInt, ManagedReference, Hash128,
}

/// <summary>A copy of an object's YAML that tools edit and then apply.</summary>
public sealed class SerializedObject : IDisposable
{
    private YamlNode root = null!;

    public SerializedObject(Object target)
    {
        targetObject = target;
        Update();
    }

    public SerializedObject(Object[] targets) : this(targets[0]) { }

    public Object targetObject { get; }
    public Object[] targetObjects => [targetObject];
    public bool isEditingMultipleObjects => false;
    public bool hasModifiedProperties { get; internal set; }

    private IReadOnlyList<object>? managed;
    /// <summary>What fields marked with SerializeReference hold, by the numbers in the YAML.</summary>
    internal IReadOnlyList<object> Managed => managed ??= ScriptFields.ManagedObjects(targetObject);

    public void Update()
    {
        managed = null;
        root = targetObject is IScript ? ScriptFields.Snapshot(targetObject) : targetObject.CompleteCopy();
        if (targetObject is Avatar)
            PackedLists.Unpack(root);
        hasModifiedProperties = false;
    }
    public bool UpdateIfRequiredOrScript()
    {
        Update();
        return true;
    }

    public SerializedProperty? FindProperty(string path) => GetIterator().FindPropertyRelative(path);
    public SerializedProperty GetIterator() =>
        new(this, "", "", root, targetObject is IScript ? targetObject.GetType() : null, isRoot: true);

    public bool ApplyModifiedProperties() => ApplyModifiedPropertiesWithoutUndo();

    public bool ApplyModifiedPropertiesWithoutUndo()
    {
        if (!hasModifiedProperties)
            return false;
        targetObject.Node.Entries.Clear();
        targetObject.Node.Entries.AddRange(root.Clone().Entries);
        if (targetObject is Avatar avatar)
        {
            PackedLists.Pack(avatar.Node);
            avatar.ForgetBones();
        }
        targetObject.MarkDirty();
        (targetObject as Material)?.ForgetProperties();
        (targetObject as IScript)?.ReadFields();
        hasModifiedProperties = false;
        return true;
    }

    public void Dispose() { }
}

/// <summary>A place in a <see cref="SerializedObject"/>. Moving on makes it another place.</summary>
public sealed class SerializedProperty : IDisposable, IEnumerable
{
    private const string SizeName = "size", SizePath = ".Array.size";

    private readonly SerializedObject owner;
    private YamlNode node;
    /// <summary>The C# type of a script's field. YAML alone doesn't tell 1 from 1.0 or true.</summary>
    private Type? declared;
    private bool isRoot;
    /// <summary>Set when this is the length of a list: the list's own place.</summary>
    private SerializedProperty? sized;
    /// <summary>What <see cref="Next"/> has yet to visit, nearest last.</summary>
    private readonly Stack<SerializedProperty> ahead = new();

    internal SerializedProperty(SerializedObject owner, string path, string name, YamlNode node, Type? declared, bool isRoot = false) =>
        (this.owner, propertyPath, this.name, this.node, this.declared, this.isRoot) = (owner, path, name, node, declared, isRoot);

    public string propertyPath { get; private set; }
    public string name { get; private set; }
    public SerializedObject serializedObject => owner;

    /// <summary>Items of a list are called by their first text, as in the inspector.</summary>
    public string displayName =>
        IsPair(node) ? node.Entries[0].Key
        : node.Kind == YamlKind.Map && node.Entries.Count > 0 && node.Entries[0].Value is { Kind: YamlKind.Scalar, Text.Length: > 0 } first ? first.Text
        : ObjectNames.NicifyVariableName(name);

    public SerializedPropertyType propertyType => sized is not null ? SerializedPropertyType.ArraySize : declared switch
    {
        null => TypeByLooks,
        _ when declared.IsEnum => SerializedPropertyType.Enum,
        _ when declared == typeof(bool) => SerializedPropertyType.Boolean,
        _ when declared == typeof(float) || declared == typeof(double) => SerializedPropertyType.Float,
        _ when declared == typeof(char) => SerializedPropertyType.Character,
        _ when declared.IsPrimitive => SerializedPropertyType.Integer,
        _ when declared == typeof(string) => SerializedPropertyType.String,
        _ when typeof(Object).IsAssignableFrom(declared) => SerializedPropertyType.ObjectReference,
        _ when declared == typeof(LayerMask) => SerializedPropertyType.LayerMask,
        _ when declared == typeof(AnimationCurve) => SerializedPropertyType.AnimationCurve,
        _ when declared == typeof(Gradient) => SerializedPropertyType.Gradient,
        _ when declared == typeof(Color) || declared == typeof(Color32) => SerializedPropertyType.Color,
        _ when declared == typeof(Quaternion) => SerializedPropertyType.Quaternion,
        _ when declared == typeof(Bounds) => SerializedPropertyType.Bounds,
        _ when declared == typeof(Rect) => SerializedPropertyType.Rect,
        _ when declared == typeof(RectInt) => SerializedPropertyType.RectInt,
        _ when declared == typeof(BoundsInt) => SerializedPropertyType.BoundsInt,
        _ when declared == typeof(Vector2Int) => SerializedPropertyType.Vector2Int,
        _ when declared == typeof(Vector3Int) => SerializedPropertyType.Vector3Int,
        _ => TypeByLooks,
    };

    private SerializedPropertyType TypeByLooks => node.Kind switch
    {
        YamlKind.Scalar when long.TryParse(node.Text, out _) => IsPartOfVector || IsShapeWeight ? SerializedPropertyType.Float : SerializedPropertyType.Integer,
        YamlKind.Scalar when float.TryParse(node.Text, System.Globalization.CultureInfo.InvariantCulture, out _) => SerializedPropertyType.Float,
        YamlKind.Scalar => SerializedPropertyType.String,
        YamlKind.Map when node.Entries is [{ Key: ScriptFields.ManagedId }] => SerializedPropertyType.ManagedReference,
        YamlKind.Map when IsReference(node) => SerializedPropertyType.ObjectReference,
        YamlKind.Map when node.Find("r") is not null && node.Find("a") is not null => SerializedPropertyType.Color,
        YamlKind.Map when node.Find("w") is not null => SerializedPropertyType.Vector4,
        YamlKind.Map when node.Find("z") is not null => SerializedPropertyType.Vector3,
        YamlKind.Map when node.Find("x") is not null => SerializedPropertyType.Vector2,
        _ => SerializedPropertyType.Generic,
    };

    private bool IsPartOfVector => name is "x" or "y" or "z" or "w" or "r" or "g" or "b" or "a";
    private bool IsShapeWeight => propertyPath.StartsWith("m_BlendShapeWeights.", StringComparison.Ordinal);
    private static bool IsReference(YamlNode node) => node.Target is not null || node.Find("fileID") is not null;
    /// <summary>Unity saves a dictionary as a list of maps with one entry each.</summary>
    private static bool IsPair(YamlNode node) => node.Kind == YamlKind.Map && !node.IsInline && node.Entries.Count == 1;

    public bool isArray => node.Kind == YamlKind.Sequence || IsDictionary;
    private bool IsItem => propertyPath.EndsWith(']');
    private bool IsDictionary => name is "stringTagMap" or "m_TOS" && node.Kind == YamlKind.Map;

    public bool hasMultipleDifferentValues => false;
    public bool hasChildren => Children().Any();
    public bool editable => true;
    public int depth => propertyPath.Count(c => c == '.');
    public int fixedBufferSize => 0;

    /// <summary>The same for places that hold the same.</summary>
    public uint contentHash
    {
        get
        {
            var hash = new HashCode();
            Add(node);
            return unchecked((uint)hash.ToHashCode());
            void Add(YamlNode part)
            {
                hash.Add(part.Kind);
                if (part.Target is { } target)
                    hash.Add(target);
                else if (part.Kind == YamlKind.Scalar)
                    hash.Add(part.Text);
                else if (part.IsUnread)
                    hash.AddBytes(part.UnreadText);
                else if (part.Kind == YamlKind.Sequence)
                    part.Items.ForEach(Add);
                else
                    foreach (var (key, value) in part.Entries)
                    {
                        hash.Add(key);
                        Add(value);
                    }
            }
        }
    }

    public int arraySize
    {
        get => IsDictionary ? node.Entries.Count : node.Kind == YamlKind.Sequence ? node.Items.Count : 0;
        set
        {
            if (node.Items.Count > value)
                node.Items.RemoveRange(value, node.Items.Count - value);
            while (node.Items.Count < value)
                node.Items.Add(node.Items.Count > 0 ? node.Items[^1].Clone() : YamlNode.Scalar(""));
            Changed();
        }
    }

    public SerializedProperty GetArrayElementAtIndex(int index)
    {
        var path = $"{propertyPath}.Array.data[{index}]";
        if (!IsDictionary)
            return new(owner, path, "data", node.Items[index], declared is null ? null : ScriptFields.TypeOfItems(declared));
        var pair = YamlNode.Map();
        pair.Entries.Add(node.Entries[index]);
        return new(owner, path, "data", pair, null);
    }

    public bool MoveArrayElement(int from, int to)
    {
        if (from >= arraySize || to >= arraySize)
            return false;
        var moved = node.Items[from];
        node.Items.RemoveAt(from);
        node.Items.Insert(to, moved);
        Changed();
        return true;
    }

    private SerializedProperty Size() =>
        new(owner, propertyPath + SizePath, SizeName, YamlNode.Scalar(arraySize), typeof(int)) { sized = Copy() };

    public void InsertArrayElementAtIndex(int index)
    {
        node.Items.Insert(index, index > 0 ? node.Items[index - 1].Clone() : node.Items.FirstOrDefault()?.Clone() ?? YamlNode.Scalar(""));
        Changed();
    }

    public void DeleteArrayElementAtIndex(int index)
    {
        if (IsDictionary)
            node.Entries.RemoveAt(index);
        else
            node.Items.RemoveAt(index);
        Changed();
    }

    public void ClearArray()
    {
        node.Items.Clear();
        Changed();
    }

    public SerializedProperty? FindPropertyRelative(string path)
    {
        if (path.EndsWith(SizePath, StringComparison.Ordinal))
            return FindPropertyRelative(path[..^SizePath.Length])?.Size();
        var at = this;
        foreach (var part in path.Replace(".Array.data[", ".[", StringComparison.Ordinal).Split('.'))
        {
            var next = part.StartsWith('[') ? at.GetArrayElementAtIndex(int.Parse(part.AsSpan(1, part.Length - 2)))
                : part == "first" && IsPair(at.node) ? at.Child(part, YamlNode.Scalar(at.node.Entries[0].Key))
                : part == "second" && IsPair(at.node) ? at.Child(part, at.node.Entries[0].Value)
                : at.node.Find(part) is { } found ? at.Child(part, found)
                : null;
            if (next is null)
                return null;
            at = next;
        }
        return at;
    }

    private SerializedProperty Child(string name, YamlNode node) =>
        new(owner, propertyPath.Length == 0 ? name : $"{propertyPath}.{name}", name, node,
            declared is null ? null : ScriptFields.TypeOfField(declared, name));

    private IEnumerable<SerializedProperty> Children()
    {
        if (isArray)
            return Enumerable.Range(0, arraySize).Select(GetArrayElementAtIndex);
        if (IsItem && IsPair(node))
            return [FindPropertyRelative("first")!, FindPropertyRelative("second")!];
        return node.Kind == YamlKind.Map && !IsReference(node) ? node.Entries.Select(e => Child(e.Key, e.Value)) : [];
    }

    public bool Next(bool enterChildren)
    {
        if (sized is not null)
            // Only now is it known how many there are: the length may just have been changed.
            Visit(sized.Children());
        else if (node.IsUnread)
            // Walks look for references, and keys have none; indexing still gets to them.
            Visit([]);
        else if ((enterChildren || isRoot) && isArray)
            Visit([Size()]);
        else if (enterChildren || isRoot)
            Visit(Children());
        isRoot = false;
        if (!ahead.TryPop(out var next))
            return false;
        (propertyPath, name, node, declared, sized) = (next.propertyPath, next.name, next.node, next.declared, next.sized);
        return true;
        void Visit(IEnumerable<SerializedProperty> children)
        {
            foreach (var child in children.Reverse())
                ahead.Push(child);
        }
    }

    /// <summary>Where <see cref="Next"/> gets to after all that is in this.</summary>
    public SerializedProperty GetEndProperty()
    {
        var end = Copy();
        end.sized = null;
        return end.Next(false) ? end : new(owner, "", "", YamlNode.Map(), null);
    }

    public static bool EqualContents(SerializedProperty a, SerializedProperty b) =>
        a.node == b.node || (a.sized is { } list && b.sized is { } other && list.node == other.node);
    public bool NextVisible(bool enterChildren) => Next(enterChildren);

    public SerializedProperty Copy()
    {
        var copy = new SerializedProperty(owner, propertyPath, name, node, declared, isRoot) { sized = sized };
        foreach (var next in ahead.Reverse())
            copy.ahead.Push(next);
        return copy;
    }

    public IEnumerator GetEnumerator() => Children().GetEnumerator();

    private void Changed() => owner.hasModifiedProperties = true;

    private void SetText(YamlNode value)
    {
        node.Text = value.Text;
        Changed();
    }

    private void SetParts(YamlNode value)
    {
        foreach (var (part, number) in value.Entries)
            node.Set(part, number);
        Changed();
    }

    public string stringValue
    {
        get => node.Kind == YamlKind.Scalar ? node.Text : "";
        set => SetText(YamlNode.Scalar(value));
    }
    public float floatValue
    {
        get => node.AsFloat();
        set => SetText(YamlNode.Scalar(value));
    }
    public int intValue
    {
        get => (int)node.AsLong();
        set
        {
            if (sized is not null)
                sized.arraySize = value;
            SetText(YamlNode.Scalar(value));
        }
    }
    public long longValue
    {
        get => node.AsLong();
        set => SetText(YamlNode.Scalar(value));
    }
    public int enumValueIndex
    {
        get => intValue;
        set => intValue = value;
    }
    public bool boolValue
    {
        get => node.AsLong() != 0;
        set => SetText(YamlNode.Scalar(value));
    }
    public Color colorValue
    {
        get => YamlValues.Color(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector2 vector2Value
    {
        get => YamlValues.Vector2(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector3 vector3Value
    {
        get => YamlValues.Vector3(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector4 vector4Value
    {
        get => YamlValues.Vector4(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Quaternion quaternionValue
    {
        get => YamlValues.Quaternion(node);
        set => SetParts(YamlValues.Of(value));
    }

    public Vector2Int vector2IntValue
    {
        get => YamlValues.Vector2Int(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector3Int vector3IntValue
    {
        get => YamlValues.Vector3Int(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Rect rectValue
    {
        get => YamlValues.Rect(node);
        set => SetParts(YamlValues.Of(value));
    }
    public RectInt rectIntValue
    {
        get => YamlValues.RectInt(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Bounds boundsValue
    {
        get => YamlValues.Bounds(node);
        set => SetParts(YamlValues.Of(value));
    }
    public BoundsInt boundsIntValue
    {
        get => new(YamlValues.Vector3Int(node.Find("m_Position")), YamlValues.Vector3Int(node.Find("m_Size")));
        set
        {
            node.Set("m_Position", YamlValues.Of(value.position));
            node.Set("m_Size", YamlValues.Of(value.size));
            Changed();
        }
    }

    public AnimationCurve animationCurveValue
    {
        get => AnimationCurve.FromYaml(node);
        set
        {
            node.Entries.Clear();
            node.Entries.AddRange(value.ToYaml().Entries);
            Changed();
        }
    }

    public Object? objectReferenceValue
    {
        get => owner.targetObject.Resolve(node, typeof(Object));
        set
        {
            node.Entries.Clear();
            node.Target = value == null ? YamlNode.NoTarget : value;
            Changed();
        }
    }
    public bool prefabOverride => false;
    /// <summary>The object itself: changes to it don't need applying.</summary>
    public object? managedReferenceValue => owner.Managed.ElementAtOrDefault((int)node.Long(ScriptFields.ManagedId) - ScriptFields.FirstManagedId);
    public string managedReferenceFullTypename =>
        managedReferenceValue?.GetType() is { } type ? $"{type.Assembly.GetName().Name} {type.FullName}" : "";
    public Object? exposedReferenceValue
    {
        get => objectReferenceValue;
        set => objectReferenceValue = value;
    }
    public int objectReferenceInstanceIDValue =>
        objectReferenceValue is { } found ? found.GetInstanceID() : (int)node.Long("fileID");

    public void Dispose() { }
}
