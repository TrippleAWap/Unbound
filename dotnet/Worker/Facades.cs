using System.Reflection.Metadata;
using System.Reflection.PortableExecutable;
using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Object = UnityEngine.Object;

namespace UnboundTools;

/// <summary>Assemblies with the names of Unity's that point prebuilt tools to the shim.</summary>
internal sealed class Facades(IReadOnlyCollection<MetadataReference> references)
{
    /// <summary>One assembly has all stand-ins, so that no type exists twice.</summary>
    private const string StandIns = "Unity.StandIns";

    private readonly Dictionary<string, byte[]> made = new(StringComparer.OrdinalIgnoreCase);
    private readonly HashSet<string> used = new(StringComparer.OrdinalIgnoreCase);
    private readonly MissingTypes missing = new();

    public static bool IsUnitys(string name) =>
        name.StartsWith("UnityEngine", StringComparison.Ordinal) || name.StartsWith("UnityEditor", StringComparison.Ordinal)
        || name.StartsWith("Unity.", StringComparison.Ordinal);

    /// <summary>Takes note of what a prebuilt library needs of Unity; all come before the first <see cref="Make"/>.</summary>
    public void AddLibrary(byte[] image)
    {
        using var file = new PEReader(new MemoryStream(image));
        var reader = file.GetMetadataReader();
        foreach (var handle in reader.AssemblyReferences)
            if (reader.GetString(reader.GetAssemblyReference(handle).Name) is var name && IsUnitys(name))
                used.Add(name);
        missing.Add(reader);
    }

    public IEnumerable<byte[]> All => used.Append(StandIns).Select(Make);

    private static string NameInCode(Type type) => type.IsGenericTypeDefinition
        ? $"{type.Namespace}.{type.Name[..type.Name.IndexOf('`')]}<{new string(',', type.GetGenericArguments().Length - 1)}>"
        : type.FullName!;

    public byte[] Make(string name)
    {
        if (made.TryGetValue(name, out var known))
            return known;
        var isStandIns = string.Equals(name, StandIns, StringComparison.OrdinalIgnoreCase);
        var compilation = CSharpCompilation.Create(
            name,
            [CSharpSyntaxTree.ParseText(isStandIns ? missing.Declarations : Forwards())],
            isStandIns ? references : references.Append(MetadataReference.CreateFromImage(Make(StandIns))),
            new(OutputKind.DynamicallyLinkedLibrary)
        );
        using var image = new MemoryStream();
        var result = compilation.Emit(image);
        if (!result.Success)
            throw new InvalidOperationException($"{name}: {result.Diagnostics.First(d => d.Severity == DiagnosticSeverity.Error)}");
        return made[name] = image.ToArray();
    }

    private string Forwards()
    {
        var shims = typeof(Object).Assembly.GetExportedTypes()
            .Where(t => !t.IsNested && t.Namespace?.StartsWith(nameof(UnityShim), StringComparison.Ordinal) != true)
            .Select(NameInCode);
        var source = new StringBuilder();
        foreach (var name in shims.Concat(missing.Names))
            source.AppendLine($"[assembly: System.Runtime.CompilerServices.TypeForwardedTo(typeof(global::{name}))]");
        return source.ToString();
    }
}
