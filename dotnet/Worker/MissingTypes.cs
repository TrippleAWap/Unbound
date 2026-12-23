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

    private readonly Dictionary<string, SortedDictionary<string, Kind>> byAssembly = new(StringComparer.OrdinalIgnoreCase);

    public void Add(MetadataReader reader)
    {
        var structs = new HashSet<TypeReferenceHandle>();
        ReadSignatures(reader, new StructFinder(structs));
        var interfaces = reader.TypeDefinitions
            .SelectMany(t => reader.GetTypeDefinition(t).GetInterfaceImplementations())
            .Select(i => reader.GetInterfaceImplementation(i).Interface)
            .ToHashSet();
        foreach (var handle in reader.TypeReferences)
        {
            var type = reader.GetTypeReference(handle);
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
            if (!byAssembly.TryGetValue(assembly, out var types))
                byAssembly[assembly] = types = new(StringComparer.Ordinal);
            if (kind != Kind.Class || !types.ContainsKey(name))
                types[name] = kind;
        }
    }

    /// <summary>C# that declares the ones of an assembly.</summary>
    public string Declare(string assembly)
    {
        var code = new StringBuilder();
        if (byAssembly.TryGetValue(assembly, out var types))
            foreach (var (name, kind) in types)
                code.AppendLine(Declaration(name, kind));
        return code.ToString();
    }

    private static string Declaration(string name, Kind kind)
    {
        var dot = name.LastIndexOf('.');
        var parts = name[(dot + 1)..].Split('`');
        var parameters = parts.Length == 1 ? ""
            : $"<{string.Join(", ", Enumerable.Range(0, int.Parse(parts[1])).Select(i => $"T{i}"))}>";
        var declared = kind switch
        {
            Kind.Struct => $"public struct {parts[0]}{parameters} {{ }}",
            Kind.Interface => $"public interface {parts[0]}{parameters} {{ }}",
            Kind.Attribute => $"public class {parts[0]}{parameters} : System.Attribute {{ }}",
            _ => $"public class {parts[0]}{parameters} {{ }}",
        };
        return dot <= 0 ? declared : $"namespace {name[..dot]} {{ {declared} }}";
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
