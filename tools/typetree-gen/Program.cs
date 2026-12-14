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

using System.Text.Json;
using System.Text.Json.Nodes;
using Mono.Cecil;

const int Align = 0x4000;
const int AnyChildAligns = 0x8000;
const int HideInEditor = 0x1;          // [HideInInspector]; inherited by the whole field subtree
const int TreatAsBool = 0x100;         // bool; inherited by the whole field subtree
const int FlowStyle = 0x200000;        // YAML flow mapping (Vector3f, Quaternionf, ...)

string? dumpPath = null, outPath = null;
var classIds = new List<int>();
var dlls = new List<string>();
var scripts = new List<string>();
for (int i = 0; i < args.Length; i++)
{
    switch (args[i])
    {
        case "--dump": dumpPath = args[++i]; break;
        case "--out": outPath = args[++i]; break;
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
var classesOut = new JsonObject();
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

var scriptsOut = new JsonArray();
foreach (var name in scripts)
{
    var type = FindType(name) ?? throw new Exception($"script {name} not found");
    var nodes = new List<Node>();
    // MonoBehaviour header fields come from the native MonoBehaviour tree.
    Flatten(DumpRoot(114), 0, nodes);
    EmitFields(type, 1, nodes, 0);
    FixFlags(nodes);
    scriptsOut.Add(new JsonObject
    {
        ["class"] = type.Name,
        ["namespace"] = type.Namespace,
        ["assembly"] = Path.GetFileName(type.Module.FileName),
        ["nodes"] = ToJson(nodes),
    });
    Console.WriteLine($"{type.FullName}: {nodes.Count} nodes");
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

record Node(int Level, string Type, string Name, int Size, int TypeFlags, int Meta, int Version, int Index = 0);
