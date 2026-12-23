using System.Collections.Immutable;
using System.Reflection.Metadata;
using System.Reflection.Metadata.Ecma335;
using System.Text;
using Object = UnityEngine.Object;

namespace UnboundTools;

/// <summary>Types of Unity that prebuilt tools name and the shim lacks. .NET refuses to load a
/// class with a field or method of an unknown type, even when that part never runs, so they get
/// empty stand-ins.</summary>
internal sealed class MissingTypes
{
    private const byte ValueTypeKind = 0x11;

    private enum Kind { Class, Struct, Interface, Attribute }

    private readonly SortedDictionary<string, Kind> types = new(StringComparer.Ordinal);

    /// <summary>What libraries use inside of types, by the outer type's name.</summary>
    private readonly Dictionary<string, SortedDictionary<string, Kind>> nested = new(StringComparer.Ordinal);

    public void Add(MetadataReader reader)
    {
        var structs = new HashSet<TypeReferenceHandle>();
        ReadSignatures(reader, new StructFinder(structs));
        var interfaces = reader.TypeDefinitions
            .SelectMany(t => reader.GetTypeDefinition(t).GetInterfaceImplementations())
            .Select(i => GenericTypeOf(reader, reader.GetInterfaceImplementation(i).Interface))
            .ToHashSet();
        foreach (var handle in reader.TypeReferences)
        {
            var type = reader.GetTypeReference(handle);
            if (type.ResolutionScope.Kind == HandleKind.TypeReference)
                AddNested(reader, handle, structs.Contains(handle) ? Kind.Struct : Kind.Class);
            if (type.ResolutionScope.Kind != HandleKind.AssemblyReference)
                continue;
            var assembly = reader.GetString(reader.GetAssemblyReference((AssemblyReferenceHandle)type.ResolutionScope).Name);
            var name = $"{reader.GetString(type.Namespace)}.{reader.GetString(type.Name)}";
            if (!Facades.IsUnitys(assembly) || typeof(Object).Assembly.GetType(name) is not null)
                continue;
            var kind = structs.Contains(handle) ? Kind.Struct
                : interfaces.Contains(handle) ? Kind.Interface
                : name.EndsWith("Attribute", StringComparison.Ordinal) ? Kind.Attribute
                : Kind.Class;
            if (kind != Kind.Class || !types.ContainsKey(name))
                types[name] = kind;
        }
    }

    private void AddNested(MetadataReader reader, TypeReferenceHandle handle, Kind kind)
    {
        var type = reader.GetTypeReference(handle);
        var outer = reader.GetTypeReference((TypeReferenceHandle)type.ResolutionScope);
        var name = $"{reader.GetString(outer.Namespace)}.{reader.GetString(outer.Name)}";
        if (!nested.TryGetValue(name, out var inside))
            nested[name] = inside = new(StringComparer.Ordinal);
        inside[reader.GetString(type.Name)] = kind;
    }

    /// <summary>The type itself, or the open one of a generic instance.</summary>
    private static EntityHandle GenericTypeOf(MetadataReader reader, EntityHandle type)
    {
        if (type.Kind != HandleKind.TypeSpecification)
            return type;
        var signature = reader.GetBlobReader(reader.GetTypeSpecification((TypeSpecificationHandle)type).Signature);
        return signature.ReadSignatureTypeCode() == SignatureTypeCode.GenericTypeInstance && signature.ReadByte() is var _
            ? signature.ReadTypeHandle()
            : type;
    }

    /// <summary>C# that declares them all.</summary>
    public string Declarations => string.Join('\n', types.Select(t => Declaration(t.Key, t.Value)));

    /// <summary>As <c>typeof</c> takes them: <c>Name&lt;,&gt;</c> for a generic one.</summary>
    public IEnumerable<string> Names => types.Keys.Select(name =>
    {
        var parts = name.TrimStart('.').Split('`');
        return parts.Length == 1 ? parts[0] : $"{parts[0]}<{new string(',', int.Parse(parts[1]) - 1)}>";
    });

    private string Declaration(string name, Kind kind)
    {
        var dot = name.LastIndexOf('.');
        var inside = nested.TryGetValue(name, out var inner)
            ? string.Concat(inner.Select(t => TypeDeclaration(t.Key, t.Value, "")))
            : "";
        var declared = TypeDeclaration(name[(dot + 1)..], kind, inside);
        return dot <= 0 ? declared : $"namespace {name[..dot]} {{ {declared} }}";
    }

    private static string TypeDeclaration(string name, Kind kind, string inside)
    {
        var parts = name.Split('`');
        var parameters = parts.Length == 1 ? ""
            : $"<{string.Join(", ", Enumerable.Range(0, int.Parse(parts[1])).Select(i => $"T{i}"))}>";
        return kind switch
        {
            Kind.Struct => $"public struct {parts[0]}{parameters} {{ {inside} }}",
            Kind.Interface => $"public interface {parts[0]}{parameters} {{ {inside} }}",
            Kind.Attribute => $"public class {parts[0]}{parameters} : System.Attribute {{ {inside} }}",
            _ => $"public class {parts[0]}{parameters} {{ {inside} }}",
        };
    }

    private static void ReadSignatures(MetadataReader reader, StructFinder finder)
    {
        foreach (var handle in reader.FieldDefinitions)
            reader.GetFieldDefinition(handle).DecodeSignature(finder, null);
        foreach (var handle in reader.MethodDefinitions)
            reader.GetMethodDefinition(handle).DecodeSignature(finder, null);
        foreach (var handle in reader.MemberReferences)
        {
            var member = reader.GetMemberReference(handle);
            if (member.GetKind() == MemberReferenceKind.Field)
                member.DecodeFieldSignature(finder, null);
            else
                member.DecodeMethodSignature(finder, null);
        }
        for (var row = 1; row <= reader.GetTableRowCount(TableIndex.TypeSpec); row++)
            reader.GetTypeSpecification(MetadataTokens.TypeSpecificationHandle(row))
                .DecodeSignature(finder, null);
        for (var row = 1; row <= reader.GetTableRowCount(TableIndex.StandAloneSig); row++)
        {
            var signature = reader.GetStandaloneSignature(MetadataTokens.StandaloneSignatureHandle(row));
            if (reader.GetBlobReader(signature.Signature).ReadSignatureHeader().Kind == SignatureKind.LocalVariables)
                signature.DecodeLocalSignature(finder, null);
        }
    }

    /// <summary>Only signatures tell whether a type of another assembly is a struct.</summary>
    private sealed class StructFinder(HashSet<TypeReferenceHandle> structs) : ISignatureTypeProvider<bool, object?>
    {
        public bool GetTypeFromReference(MetadataReader reader, TypeReferenceHandle handle, byte rawTypeKind) =>
            rawTypeKind == ValueTypeKind && structs.Add(handle);

        public bool GetTypeFromSpecification(MetadataReader reader, object? context, TypeSpecificationHandle handle, byte rawTypeKind) =>
            reader.GetTypeSpecification(handle).DecodeSignature(this, context);

        public bool GetArrayType(bool elementType, ArrayShape shape) => false;
        public bool GetByReferenceType(bool elementType) => false;
        public bool GetFunctionPointerType(MethodSignature<bool> signature) => false;
        public bool GetGenericInstantiation(bool genericType, ImmutableArray<bool> typeArguments) => false;
        public bool GetGenericMethodParameter(object? context, int index) => false;
        public bool GetGenericTypeParameter(object? context, int index) => false;
        public bool GetModifiedType(bool modifier, bool unmodifiedType, bool isRequired) => false;
        public bool GetPinnedType(bool elementType) => false;
        public bool GetPointerType(bool elementType) => false;
        public bool GetPrimitiveType(PrimitiveTypeCode typeCode) => false;
        public bool GetSZArrayType(bool elementType) => false;
        public bool GetTypeFromDefinition(MetadataReader reader, TypeDefinitionHandle handle, byte rawTypeKind) => false;
    }
}
