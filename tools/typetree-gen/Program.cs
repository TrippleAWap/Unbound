// typetree-gen: builds Unity 2022.3 type trees for (1) built-in classes, copied from an
// AssetRipper TypeTreeDumps InfoJson file, and (2) MonoBehaviour scripts, generated from .NET
// assemblies with Unity's managed serialization rules.
//
// Conventions were checked against real Unity 2022.3.22f1 bundles (see docs/typetrees.md):
//   bool -> UInt8 meta 0x4100; enum -> int; UnityEngine.Object field -> PPtr<$T> with
//   m_FileID/m_PathID meta 0x800001; string -> string(0x8000) / Array(0x4001) / size,data(0x1);
//   class array -> parent named after the element type; meta 0x8000 = some descendant aligns;
//   [HideInInspector] -> 0x1 on the field's whole subtree; Vector3f/Quaternionf carry 0x200000
//   down to their floats; class nodes get the plain sum of fixed child sizes.
// The VRChat SDK script trees this writes match Unity's node for node (all fields, flags, sizes).
// Field kinds the SDK scripts don't use (Color, Rect, curves, lists of value types) are unchecked.
//
// Usage:
//   typetree-gen --dump <InfoJson> --out <file.json> --classes 1,4,... \
//                --dll <a.dll> [--dll ...] --script <Namespace.Class> [--script ...]
//
// `--keep <file.json>` starts from an earlier output: its scripts and classes stay unless this
// run writes them again, so classes can be added without the SDK's DLLs.

using System.Text.Json;
using System.Text.Json.Nodes;
using Mono.Cecil;

const int Align = 0x4000;
const int AnyChildAligns = 0x8000;
const int HideInEditor = 0x1;          // [HideInInspector]; inherited by the whole field subtree
const int TreatAsBool = 0x100;         // bool; inherited by the whole field subtree
const int FlowStyle = 0x200000;        // YAML flow mapping (Vector3f, Quaternionf, ...)

string? dumpPath = null, outPath = null, keepPath = null;
var classIds = new List<int>();
var dlls = new List<string>();
var scripts = new List<string>();
for (int i = 0; i < args.Length; i++)
{
    switch (args[i])
    {
        case "--dump": dumpPath = args[++i]; break;
        case "--out": outPath = args[++i]; break;
        case "--keep": keepPath = args[++i]; break;
        case "--classes": classIds.AddRange(args[++i].Split(',').Select(int.Parse)); break;
        case "--dll": dlls.Add(args[++i]); break;
        case "--script": scripts.Add(args[++i]); break;
        default: throw new ArgumentException($"unknown arg {args[i]}");
    }
}
if (dumpPath == null || outPath == null) throw new ArgumentException("--dump and --out are required");

var dump = JsonNode.Parse(File.ReadAllText(dumpPath))!;
var dumpClasses = dump["Classes"]!.AsArray();

// Unity value types used by managed fields, keyed by C# full name -> native type name.
var unityValueTypes = new Dictionary<string, string>
{
    ["UnityEngine.Vector2"] = "Vector2f",
    ["UnityEngine.Vector3"] = "Vector3f",
    ["UnityEngine.Vector4"] = "Vector4f",
    ["UnityEngine.Quaternion"] = "Quaternionf",
    ["UnityEngine.Color"] = "ColorRGBA",
    ["UnityEngine.Rect"] = "Rectf",
    ["UnityEngine.Bounds"] = "AABB",
    ["UnityEngine.LayerMask"] = "BitField",
    ["UnityEngine.Matrix4x4"] = "Matrix4x4f",
    ["UnityEngine.AnimationCurve"] = "AnimationCurve",
    ["UnityEngine.Gradient"] = "Gradient",
};

// Native subtrees for those value types. A native field's root meta mixes the type's own flags
// (e.g. flow-mapping style on Vector3f, inherited by its floats) with flags of the field that
// uses it (hide, align, ...). Managed fields carry only the type's own flags, so pick the most
// common use whose root has nothing beyond align and flow style.
var nativeSubtrees = new Dictionary<string, JsonNode>();
var initCache = new Dictionary<string, Dictionary<string, JsonNode>>();
var nativeUses = new Dictionary<string, List<JsonNode>>();
void Collect(JsonNode n)
{
    var t = (string)n["TypeName"]!;
    if (unityValueTypes.ContainsValue(t) && ((int)n["MetaFlag"]! & ~(Align | AnyChildAligns | FlowStyle)) == 0)
    {
        if (!nativeUses.TryGetValue(t, out var l)) nativeUses[t] = l = new List<JsonNode>();
        l.Add(n);
    }
    foreach (var c in n["SubNodes"]!.AsArray()) Collect(c!);
}
foreach (var c in dumpClasses)
    if (c!["ReleaseRootNode"] is JsonNode r) Collect(r);
foreach (var (t, uses) in nativeUses)
    nativeSubtrees[t] = uses.GroupBy(u => (int)u["MetaFlag"]! & ~Align).OrderByDescending(g => g.Count()).First().First();

JsonNode DumpRoot(int classId) =>
    dumpClasses.First(c => (int)c!["TypeID"]! == classId)!["ReleaseRootNode"]
    ?? throw new Exception($"class {classId} has no release tree");

var output = new JsonObject
{
    ["unity_version"] = (string)dump["Version"]!,
    ["generated_by"] = "tools/typetree-gen",
};

// ---- built-in classes
var kept = keepPath == null ? null : JsonNode.Parse(File.ReadAllText(keepPath))!;
// Some dumps have no version of their own.
output["unity_version"] ??= kept?["unity_version"]?.DeepClone();
var classesOut = kept?["classes"]!.DeepClone().AsObject() ?? new JsonObject();
foreach (var id in classIds)
{
    var nodes = new List<Node>();
    Flatten(DumpRoot(id), 0, nodes);
    classesOut[id.ToString()] = new JsonObject
    {
        ["name"] = (string)dumpClasses.First(c => (int)c!["TypeID"]! == id)!["Name"]!,
        ["nodes"] = ToJson(nodes),
    };
}
output["classes"] = classesOut;

// ---- scripts
var resolver = new DefaultAssemblyResolver();
foreach (var d in dlls.Select(Path.GetDirectoryName).Distinct()) resolver.AddSearchDirectory(d!);
var modules = dlls.Select(d => ModuleDefinition.ReadModule(d, new ReaderParameters { AssemblyResolver = resolver })).ToList();
TypeDefinition? FindType(string fullName) =>
    modules.SelectMany(m => m.GetTypes()).FirstOrDefault(t => t.FullName.Replace('/', '+') == fullName.Replace('/', '+'));
TypeDefinition? TryResolve(TypeReference r)
{
    try { return r.Resolve(); } catch { return null; }
}

var scriptsOut = kept?["scripts"]!.DeepClone().AsArray() ?? new JsonArray();
var defaults = new JsonArray();
foreach (var name in scripts)
{
    var type = FindType(name) ?? throw new Exception($"script {name} not found");
    var nodes = new List<Node>();
    defaults = new JsonArray();
    // MonoBehaviour header fields come from the native MonoBehaviour tree.
    Flatten(DumpRoot(114), 0, nodes);
    EmitFields(type, 1, nodes, 0);
    FixFlags(nodes);
    if (scriptsOut.FirstOrDefault(s => (string)s!["class"]! == type.Name && (string)s["namespace"]! == type.Namespace) is JsonNode old)
        scriptsOut.Remove(old);
    scriptsOut.Add(new JsonObject
    {
        ["class"] = type.Name,
        ["namespace"] = type.Namespace,
        ["assembly"] = Path.GetFileName(type.Module.FileName),
        ["nodes"] = ToJson(nodes),
        ["defaults"] = defaults,
    });
    Console.WriteLine($"{type.FullName}: {nodes.Count} nodes, {defaults.Count} initialized fields");
}
output["scripts"] = scriptsOut;
File.WriteAllText(outPath, output.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));
Console.WriteLine($"wrote {outPath}");
return;

// ------------------------------------------------------------------------------------------

void Flatten(JsonNode n, int level, List<Node> outNodes, string? rename = null)
{
    outNodes.Add(new Node(level, (string)n["TypeName"]!, rename ?? (string)n["Name"]!, (int)n["ByteSize"]!,
        (int)n["TypeFlags"]!, (int)n["MetaFlag"]!, (int)n["Version"]!));
    foreach (var c in n["SubNodes"]!.AsArray()) Flatten(c!, level + 1, outNodes);
}

JsonArray ToJson(List<Node> nodes)
{
    var a = new JsonArray();
    foreach (var n in nodes)
        a.Add(new JsonArray(n.Level, n.Type, n.Name, n.Size, n.TypeFlags, n.Meta, n.Version));
    return a;
}

bool IsUnitySerializedField(FieldDefinition f)
{
    if (f.IsStatic || f.IsLiteral || f.IsInitOnly || f.IsNotSerialized) return false;
    bool attr(string n) => f.CustomAttributes.Any(a => a.AttributeType.FullName == n);
    if (attr("UnityEngine.SerializeReference"))
        throw new NotSupportedException($"[SerializeReference] field {f.FullName} is not supported yet");
    return f.IsPublic || attr("UnityEngine.SerializeField");
}

bool IsUnityObject(TypeReference t)
{
    for (int guard = 0; guard < 32; guard++)
    {
        if (t.FullName == "UnityEngine.Object") return true;
        var def = TryResolve(t);
        if (def == null)
            // Unresolvable UnityEngine type (no UnityEngine DLLs here): classes in the
            // UnityEngine namespaces that aren't known value types are UnityEngine.Objects.
            return t.Namespace.StartsWith("UnityEngine") && !t.IsValueType && !unityValueTypes.ContainsKey(t.FullName)
                && t.FullName != "UnityEngine.AnimationCurve" && t.FullName != "UnityEngine.Gradient";
        if (def.BaseType == null) return false;
        t = def.BaseType;
    }
    return false;
}

bool IsCollection(TypeReference t, out TypeReference elem)
{
    if (t is ArrayType at && at.Rank == 1) { elem = at.ElementType; return true; }
    if (t is GenericInstanceType g && g.ElementType.FullName == "System.Collections.Generic.List`1")
    {
        elem = g.GenericArguments[0];
        return true;
    }
    elem = t;
    return false;
}

(string name, int size, int meta)? Primitive(TypeReference t) => t.MetadataType switch
{
    MetadataType.Boolean => ("UInt8", 1, 0x100 | Align),
    MetadataType.Byte => ("UInt8", 1, Align),
    MetadataType.SByte => ("SInt8", 1, Align),
    MetadataType.Int16 => ("SInt16", 2, Align),
    MetadataType.UInt16 => ("UInt16", 2, Align),
    MetadataType.Char => ("UInt16", 2, Align),
    MetadataType.Int32 => ("int", 4, 0),
    MetadataType.UInt32 => ("unsigned int", 4, 0),
    MetadataType.Int64 => ("SInt64", 8, 0),
    MetadataType.UInt64 => ("UInt64", 8, 0),
    MetadataType.Single => ("float", 4, 0),
    MetadataType.Double => ("double", 8, 0),
    _ => null,
};

bool IsEnum(TypeReference t) => TryResolve(t)?.IsEnum == true;

// Whether Unity would serialize a field of this type at all.
bool Serializable(TypeReference t, int depth)
{
    if (depth > 7) return false;
    if (Primitive(t) != null || t.FullName == "System.String" || IsEnum(t)) return true;
    if (unityValueTypes.ContainsKey(t.FullName)) return true;
    if (IsCollection(t, out var e))
        return !IsCollection(e, out _) && Serializable(e, depth + 1);
    if (IsUnityObject(t)) return true;
    var def = TryResolve(t);
    if (def == null || def.IsAbstract || def.IsInterface || def.HasGenericParameters) return false;
    if (!def.IsSerializable) return false;
    if (def.FullName.StartsWith("System.")) return false;
    return true;
}

void EmitFields(TypeDefinition type, int level, List<Node> nodes, int depth)
{
    // Base classes first, stopping at Unity's own types.
    var chain = new Stack<TypeDefinition>();
    for (TypeDefinition? t = type; t != null;)
    {
        if (t.Namespace.StartsWith("UnityEngine") || t.FullName == "System.Object" || t.FullName == "System.ValueType") break;
        chain.Push(t);
        t = t.BaseType == null ? null : TryResolve(t.BaseType);
    }
    var seen = new HashSet<string>();
    foreach (var t in chain)
        foreach (var f in t.Fields)
        {
            if (!IsUnitySerializedField(f) || !seen.Add(f.Name)) continue;
            if (!Serializable(f.FieldType, depth)) continue;
            if (!IsUnityObject(f.FieldType) && f.FieldType.FullName == t.FullName) continue;
            int start = nodes.Count;
            EmitType(f.FieldType, f.Name, level, nodes, depth, element: false);
            if (Initializers(type).TryGetValue(f.Name, out var init))
            {
                if (Contains(init, IsUnknown)) Console.WriteLine($"  {type.FullName}.{f.Name}: initializer not read ({init.ToJsonString()})");
                else defaults.Add(new JsonArray(start, init.DeepClone()));
            }
            if (f.CustomAttributes.Any(a => a.AttributeType.FullName == "UnityEngine.HideInInspector"))
                for (int i = start; i < nodes.Count; i++) nodes[i] = nodes[i] with { Meta = nodes[i].Meta | HideInEditor };
        }
}

void EmitType(TypeReference t, string name, int level, List<Node> nodes, int depth, bool element)
{
    if (Primitive(t) is var (pn, ps, pm))
    {
        nodes.Add(new Node(level, pn, name, ps, 0, element ? pm & ~Align : pm, 1));
    }
    else if (t.FullName == "System.String")
    {
        nodes.Add(new Node(level, "string", name, -1, 0, AnyChildAligns, 1));
        nodes.Add(new Node(level + 1, "Array", "Array", -1, 1, Align | 1, 1));
        nodes.Add(new Node(level + 2, "int", "size", 4, 0, 1, 1));
        nodes.Add(new Node(level + 2, "char", "data", 1, 0, 1, 1));
    }
    else if (IsEnum(t))
    {
        nodes.Add(new Node(level, "int", name, 4, 0, 0, 1));
    }
    else if (unityValueTypes.TryGetValue(t.FullName, out var native))
    {
        var sub = new List<Node>();
        Flatten(nativeSubtrees[native], level, sub, name);
        sub[0] = sub[0] with { Meta = sub[0].Meta & ~Align };
        nodes.AddRange(sub);
    }
    else if (IsCollection(t, out var elem))
    {
        bool elemIsClass = Primitive(elem) == null && elem.FullName != "System.String" && !IsEnum(elem)
            && !IsUnityObject(elem) && !unityValueTypes.ContainsKey(elem.FullName);
        // Checked against Unity: arrays of primitives, enums and strings align after their data;
        // arrays of PPtrs and of serializable classes don't. A primitive element's own field
        // flags go on the vector node, and its bool flag on every node below it.
        bool alignArray = Primitive(elem) != null || IsEnum(elem) || elem.FullName == "System.String";
        int em = Primitive(elem) is var (_, _, epm) ? epm : 0;
        nodes.Add(new Node(level, elemIsClass ? elem.Name : "vector", name, -1, 0, em, 1));
        nodes.Add(new Node(level + 1, "Array", "Array", -1, 1, (alignArray ? Align : 0) | (em & TreatAsBool), 1));
        nodes.Add(new Node(level + 2, "int", "size", 4, 0, em & TreatAsBool, 1));
        EmitType(elem, "data", level + 2, nodes, depth + 1, element: true);
    }
    else if (IsUnityObject(t))
    {
        nodes.Add(new Node(level, $"PPtr<${t.Name}>", name, 12, 0, 0, 1));
        nodes.Add(new Node(level + 1, "int", "m_FileID", 4, 0, 0x800001, 1));
        nodes.Add(new Node(level + 1, "SInt64", "m_PathID", 8, 0, 0x800001, 1));
    }
    else
    {
        var def = TryResolve(t) ?? throw new Exception($"cannot resolve {t.FullName}");
        nodes.Add(new Node(level, t.Name, name, -1, 0, 0, 1));
        EmitFields(def, level + 1, nodes, depth + 1);
    }
}

// Field initializers: what `new T()` leaves in each serialized field. Unity constructs a script
// object (and each serializable class inside it) before loading its YAML, so a field missing
// from the YAML keeps this value. Read by evaluating the parameterless constructor, and the
// constructors and static factories it calls, as straight-line IL; evaluation stops at the first
// branch. Values: a number or string; for Unity value types (Vector3, Color, ...) the list of
// their floats in type-tree order; for serializable classes/structs an object of their fields.
// Initializers this can't evaluate are reported, and those fields keep zero defaults.
Dictionary<string, JsonNode> Initializers(TypeDefinition t)
{
    if (initCache.TryGetValue(t.FullName, out var cached)) return cached;
    var found = new Dictionary<string, JsonNode>();
    initCache[t.FullName] = found;
    // Structs: Unity zero-fills them; their values come from the enclosing initializer.
    if (t.IsValueType) return found;
    var ctor = t.Methods.FirstOrDefault(m => m.IsConstructor && !m.IsStatic && m.Parameters.Count == 0 && m.HasBody);
    if (ctor == null) return found;
    var self = new JsonObject();
    var r = Eval(ctor, self, new List<object?>(), 0, t.FullName);
    if (r is JsonNode rn && IsUnknown(rn)) Console.WriteLine($"  {t.FullName}: constructor stops early: {rn}");
    foreach (var (k, v) in self)
        if (v != null) found[k] = v.DeepClone();
    return found;
}

bool Contains(JsonNode n, Func<JsonNode?, bool> p) => p(n)
    || (n is JsonObject o && o.Any(kv => kv.Value != null && Contains(kv.Value, p)))
    || (n is JsonArray a && a.Any(x => x != null && Contains(x, p)));
double? Num(JsonValue v) =>
    v.TryGetValue<int>(out var i) ? i : v.TryGetValue<long>(out var l) ? l : v.TryGetValue<float>(out var f) ? f
    : v.TryGetValue<double>(out var d) ? d : null;
bool IsUnknown(JsonNode? v) => v is JsonValue s && s.TryGetValue<string>(out var str) && str.StartsWith("<?");
JsonNode Unknown(string why) => JsonValue.Create("<?" + why + ">")!;
JsonNode Floats(IEnumerable<float> f) => new JsonArray(f.Select(x => (JsonNode)JsonValue.Create(x)!).ToArray());

float[]? KnownGetter(string type, string getter) => (type, getter) switch
{
    ("UnityEngine.Vector2", "get_zero") => new float[] { 0, 0 },
    ("UnityEngine.Vector2", "get_one") => new float[] { 1, 1 },
    ("UnityEngine.Vector3", "get_zero") => new float[] { 0, 0, 0 },
    ("UnityEngine.Vector3", "get_one") => new float[] { 1, 1, 1 },
    ("UnityEngine.Vector3", "get_up") => new float[] { 0, 1, 0 },
    ("UnityEngine.Vector3", "get_down") => new float[] { 0, -1, 0 },
    ("UnityEngine.Vector3", "get_forward") => new float[] { 0, 0, 1 },
    ("UnityEngine.Vector3", "get_back") => new float[] { 0, 0, -1 },
    ("UnityEngine.Vector3", "get_right") => new float[] { 1, 0, 0 },
    ("UnityEngine.Vector3", "get_left") => new float[] { -1, 0, 0 },
    ("UnityEngine.Vector4", "get_zero") => new float[] { 0, 0, 0, 0 },
    ("UnityEngine.Vector4", "get_one") => new float[] { 1, 1, 1, 1 },
    ("UnityEngine.Quaternion", "get_identity") => new float[] { 0, 0, 0, 1 },
    ("UnityEngine.Color", "get_white") => new float[] { 1, 1, 1, 1 },
    ("UnityEngine.Color", "get_black") => new float[] { 0, 0, 0, 1 },
    ("UnityEngine.Color", "get_clear") => new float[] { 0, 0, 0, 0 },
    ("UnityEngine.Color", "get_red") => new float[] { 1, 0, 0, 1 },
    ("UnityEngine.Color", "get_green") => new float[] { 0, 1, 0, 1 },
    ("UnityEngine.Color", "get_blue") => new float[] { 0, 0, 1, 1 },
    ("UnityEngine.Color", "get_gray") or ("UnityEngine.Color", "get_grey") => new float[] { 0.5f, 0.5f, 0.5f, 1 },
    _ => null,
};

// A value-type local or a new object: a mutable box so `ldloca` + `stfld`/`call .ctor` reach it.
// Stack slots hold JsonNode values, Box (an address), or null.
object? Eval(MethodDefinition m, JsonObject? self, List<object?> args, int depth, string who)
{
    if (depth > 8 || !m.HasBody) return Unknown($"{m.FullName} not evaluated");
    var locals = new object?[m.Body.Variables.Count];
    var stack = new List<object?>();
    object? Pop() { if (stack.Count == 0) return null; var v = stack[^1]; stack.RemoveAt(stack.Count - 1); return v; }
    object? Arg(int i) => m.HasThis ? (i == 0 ? self : args.ElementAtOrDefault(i - 1)) : args.ElementAtOrDefault(i);
    JsonNode? Val(object? o) => o switch { Box b => b.Value, JsonNode n => n, _ => null };
    JsonObject? Obj(object? o) => o switch { Box b => b.Value as JsonObject ?? (JsonObject)(b.Value = new JsonObject()), JsonObject j => j, _ => null };
    foreach (var ins in m.Body.Instructions)
    {
        var op = ins.OpCode;
        var code = op.Code;
        if (op.FlowControl is Mono.Cecil.Cil.FlowControl.Branch or Mono.Cecil.Cil.FlowControl.Cond_Branch or Mono.Cecil.Cil.FlowControl.Throw)
            return Unknown($"branch in {m.FullName}");
        switch (code)
        {
            case Mono.Cecil.Cil.Code.Nop: break;
            case Mono.Cecil.Cil.Code.Ret: return m.ReturnType.FullName == "System.Void" ? null : Val(Pop());
            case Mono.Cecil.Cil.Code.Ldarg_0: stack.Add(Arg(0)); break;
            case Mono.Cecil.Cil.Code.Ldarg_1: stack.Add(Arg(1)); break;
            case Mono.Cecil.Cil.Code.Ldarg_2: stack.Add(Arg(2)); break;
            case Mono.Cecil.Cil.Code.Ldarg_3: stack.Add(Arg(3)); break;
            case Mono.Cecil.Cil.Code.Ldarg_S: case Mono.Cecil.Cil.Code.Ldarg:
                stack.Add(Arg(((ParameterDefinition)ins.Operand).Index + (m.HasThis ? 1 : 0))); break;
            case >= Mono.Cecil.Cil.Code.Ldloc_0 and <= Mono.Cecil.Cil.Code.Ldloc_3:
                stack.Add(Val(locals[code - Mono.Cecil.Cil.Code.Ldloc_0])?.DeepClone()); break;
            case Mono.Cecil.Cil.Code.Ldloc_S: case Mono.Cecil.Cil.Code.Ldloc:
                stack.Add(Val(locals[((Mono.Cecil.Cil.VariableDefinition)ins.Operand).Index])?.DeepClone()); break;
            case >= Mono.Cecil.Cil.Code.Stloc_0 and <= Mono.Cecil.Cil.Code.Stloc_3:
                locals[code - Mono.Cecil.Cil.Code.Stloc_0] = new Box { Value = Val(Pop()) }; break;
            case Mono.Cecil.Cil.Code.Stloc_S: case Mono.Cecil.Cil.Code.Stloc:
                locals[((Mono.Cecil.Cil.VariableDefinition)ins.Operand).Index] = new Box { Value = Val(Pop()) }; break;
            case Mono.Cecil.Cil.Code.Ldloca_S: case Mono.Cecil.Cil.Code.Ldloca:
            {
                int i = ((Mono.Cecil.Cil.VariableDefinition)ins.Operand).Index;
                if (locals[i] is not Box) locals[i] = new Box();
                stack.Add(locals[i]);
                break;
            }
            case Mono.Cecil.Cil.Code.Initobj:
                if (Pop() is Box ib) ib.Value = new JsonObject();
                break;
            case Mono.Cecil.Cil.Code.Ldc_I4_M1: stack.Add(JsonValue.Create(-1)); break;
            case >= Mono.Cecil.Cil.Code.Ldc_I4_0 and <= Mono.Cecil.Cil.Code.Ldc_I4_8:
                stack.Add(JsonValue.Create(code - Mono.Cecil.Cil.Code.Ldc_I4_0)); break;
            case Mono.Cecil.Cil.Code.Ldc_I4_S: stack.Add(JsonValue.Create((int)(sbyte)ins.Operand)); break;
            case Mono.Cecil.Cil.Code.Ldc_I4: stack.Add(JsonValue.Create((int)ins.Operand)); break;
            case Mono.Cecil.Cil.Code.Ldc_I8: stack.Add(JsonValue.Create((long)ins.Operand)); break;
            case Mono.Cecil.Cil.Code.Ldc_R4: stack.Add(JsonValue.Create((float)ins.Operand)); break;
            case Mono.Cecil.Cil.Code.Ldc_R8: stack.Add(JsonValue.Create((double)ins.Operand)); break;
            case Mono.Cecil.Cil.Code.Ldstr: stack.Add(JsonValue.Create((string)ins.Operand)); break;
            case Mono.Cecil.Cil.Code.Ldnull: stack.Add(null); break;
            case Mono.Cecil.Cil.Code.Conv_R4: case Mono.Cecil.Cil.Code.Conv_R8:
                if (Val(Pop()) is JsonValue cv && Num(cv) is double dv) stack.Add(JsonValue.Create((float)dv));
                else stack.Add(Unknown("conv"));
                break;
            case Mono.Cecil.Cil.Code.Dup: stack.Add(stack.Count > 0 ? stack[^1] : null); break;
            case Mono.Cecil.Cil.Code.Pop: Pop(); break;
            case Mono.Cecil.Cil.Code.Newarr: Pop(); stack.Add(new JsonArray()); break;
            case Mono.Cecil.Cil.Code.Stfld:
            {
                var f = (FieldReference)ins.Operand;
                var v = Val(Pop());
                if (Obj(Pop()) is JsonObject target) target[f.Name] = v?.DeepClone();
                break;
            }
            case Mono.Cecil.Cil.Code.Ldfld:
            {
                var f = (FieldReference)ins.Operand;
                stack.Add(Obj(Pop()) is JsonObject src && src[f.Name] is JsonNode fv ? fv.DeepClone() : Unknown("ldfld"));
                break;
            }
            case Mono.Cecil.Cil.Code.Call:
            case Mono.Cecil.Cil.Code.Newobj:
            {
                var mr = (MethodReference)ins.Operand;
                var callArgs = new List<object?>();
                for (int i = 0; i < mr.Parameters.Count; i++) callArgs.Insert(0, Val(Pop()));
                var dt = mr.DeclaringType.FullName;
                bool isNew = code == Mono.Cecil.Cil.Code.Newobj;
                object? target = !isNew && mr.HasThis ? Pop() : null;
                List<float>? fl = callArgs.All(a => a is JsonValue v && Num(v) != null) ? callArgs.Select(a => (float)Num((JsonValue)a!)!.Value).ToList() : null;
                if (unityValueTypes.ContainsKey(dt) && dt is not ("UnityEngine.AnimationCurve" or "UnityEngine.Gradient"))
                {
                    if (!isNew && mr.Parameters.Count == 0 && KnownGetter(dt, mr.Name) is { } k) { stack.Add(Floats(k)); break; }
                    if ((isNew || mr.Name == ".ctor") && fl != null)
                    {
                        if (dt == "UnityEngine.Color" && fl.Count == 3) fl.Add(1);
                        if (dt == "UnityEngine.Vector3" && fl.Count == 2) fl.Add(0);
                        if (isNew) stack.Add(Floats(fl)); else if (target is Box vb) vb.Value = Floats(fl);
                        break;
                    }
                    if (dt == "UnityEngine.LayerMask" && mr.Name == "op_Implicit" && callArgs.Count == 1 && callArgs[0] is JsonValue lm && Num(lm) is double bits)
                    {
                        stack.Add(new JsonArray(JsonValue.Create((long)bits)));
                        break;
                    }
                    if (dt == "UnityEngine.Quaternion" && mr.Name == "AngleAxis" && callArgs.Count == 2
                        && callArgs[0] is JsonValue ang && callArgs[1] is JsonArray ax)
                    {
                        // [uncertain] Unity's native AngleAxis in float: normalized axis, half
                        // angle in radians, (axis * sin, cos); not checked against Unity's bits.
                        float a = (float)(Num(ang) ?? 0) * (MathF.PI / 180f) * 0.5f;
                        var v = ax.Select(x => (float)(Num((JsonValue)x!) ?? 0)).ToArray();
                        float len = MathF.Sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
                        float s = MathF.Sin(a), c = MathF.Cos(a);
                        stack.Add(Floats(new[] { v[0] / len * s, v[1] / len * s, v[2] / len * s, c }));
                        break;
                    }
                    stack.Add(Unknown($"{dt}::{mr.Name}"));
                    break;
                }
                if (dt == "System.Array" && mr.Name == "Empty") { stack.Add(new JsonArray()); break; }
                if (IsCollection(mr.DeclaringType, out _) && isNew && mr.Parameters.Count == 0) { stack.Add(new JsonArray()); break; }
                if (dt == "System.Object" && mr.Name == ".ctor") break;
                var md = TryResolve(mr.DeclaringType)?.Methods.FirstOrDefault(x => x.FullName == mr.Resolve()?.FullName);
                if (md == null || !md.HasBody || !modules.Any(x => Path.GetFileName(x.FileName) == Path.GetFileName(md.Module.FileName)))
                {
                    if (isNew || mr.ReturnType.FullName != "System.Void") stack.Add(Unknown($"{dt}::{mr.Name}"));
                    break;
                }
                if (isNew)
                {
                    var o = new JsonObject();
                    // `new` of a class: its own field initializers run inside its ctor.
                    var r = Eval(md, o, callArgs, depth + 1, who);
                    stack.Add(r is JsonNode rn && IsUnknown(rn) ? rn : o);
                }
                else if (mr.HasThis)
                {
                    // base or this(...) ctor, or an instance call on a local struct.
                    var o = Obj(target);
                    var r = Eval(md, o, callArgs, depth + 1, who);
                    if (mr.ReturnType.FullName != "System.Void") stack.Add(r);
                }
                else stack.Add(Eval(md, null, callArgs, depth + 1, who));
                break;
            }
            default:
            {
                // Anything else: pop and push by the opcode's stack effect, pushing an unknown
                // value, so later initializers still evaluate. A field stored from it is
                // reported, not recorded.
                int pops = op.StackBehaviourPop switch
                {
                    Mono.Cecil.Cil.StackBehaviour.Pop0 => 0,
                    Mono.Cecil.Cil.StackBehaviour.Pop1 or Mono.Cecil.Cil.StackBehaviour.Popi or Mono.Cecil.Cil.StackBehaviour.Popref => 1,
                    Mono.Cecil.Cil.StackBehaviour.Pop1_pop1 or Mono.Cecil.Cil.StackBehaviour.Popi_pop1 or Mono.Cecil.Cil.StackBehaviour.Popi_popi
                        or Mono.Cecil.Cil.StackBehaviour.Popi_popi8 or Mono.Cecil.Cil.StackBehaviour.Popi_popr4 or Mono.Cecil.Cil.StackBehaviour.Popi_popr8
                        or Mono.Cecil.Cil.StackBehaviour.Popref_pop1 or Mono.Cecil.Cil.StackBehaviour.Popref_popi => 2,
                    Mono.Cecil.Cil.StackBehaviour.Popi_popi_popi or Mono.Cecil.Cil.StackBehaviour.Popref_popi_popi
                        or Mono.Cecil.Cil.StackBehaviour.Popref_popi_popi8 or Mono.Cecil.Cil.StackBehaviour.Popref_popi_popr4
                        or Mono.Cecil.Cil.StackBehaviour.Popref_popi_popr8 or Mono.Cecil.Cil.StackBehaviour.Popref_popi_popref => 3,
                    _ => -1,
                };
                int pushes = op.StackBehaviourPush switch
                {
                    Mono.Cecil.Cil.StackBehaviour.Push0 => 0,
                    Mono.Cecil.Cil.StackBehaviour.Push1_push1 => 2,
                    Mono.Cecil.Cil.StackBehaviour.Varpush => -1,
                    _ => 1,
                };
                if (pops < 0 || pushes < 0) return Unknown($"{code} in {m.FullName}");
                for (int i = 0; i < pops; i++) Pop();
                for (int i = 0; i < pushes; i++) stack.Add(Unknown($"{code}"));
                break;
            }
        }
    }
    return null;
}

// Pre-order indices, 0x8000 on ancestors of aligning nodes, and fixed byte sizes: Unity gives
// a class node the plain sum of its children's sizes (alignment padding not counted) when every
// child has a fixed size.
void FixFlags(List<Node> nodes)
{
    for (int i = 0; i < nodes.Count; i++) nodes[i] = nodes[i] with { Index = i };
    for (int i = nodes.Count - 1; i >= 0; i--)
    {
        int end = i + 1;
        while (end < nodes.Count && nodes[end].Level > nodes[i].Level) end++;
        bool anyAlign = false;
        int size = 0;
        bool fixedSize = end > i + 1;
        for (int c = i + 1; c < end; c++)
        {
            if ((nodes[c].Meta & (Align | AnyChildAligns)) != 0) anyAlign = true;
            if (nodes[c].Level == nodes[i].Level + 1)
            {
                if (nodes[c].Size < 0 || nodes[c].Type == "Array") fixedSize = false;
                else size += nodes[c].Size;
            }
        }
        var n = nodes[i];
        if (anyAlign && n.Level > 0) n = n with { Meta = n.Meta | AnyChildAligns };
        if (n.Level > 0 && n.Size == -1 && fixedSize && n.Type != "Array") n = n with { Size = size };
        nodes[i] = n;
    }
}

class Box { public JsonNode? Value; }

record Node(int Level, string Type, string Name, int Size, int TypeFlags, int Meta, int Version, int Index = 0);
