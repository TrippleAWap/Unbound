using System.Reflection;
using System.Security.Cryptography;
using System.Text;

namespace UnboundTools;

/// <summary>What code compiled against an assembly can depend on: only that decides whether
/// tools have to be compiled again.</summary>
internal static class PublicApi
{
    private const BindingFlags Declared =
        BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance | BindingFlags.DeclaredOnly;

    public static byte[] HashOf(Assembly assembly)
    {
        var lines = assembly.GetExportedTypes().SelectMany(Describe).Order(StringComparer.Ordinal);
        return SHA256.HashData(Encoding.UTF8.GetBytes(string.Join('\n', lines)));
    }

    private static IEnumerable<string> Describe(Type type)
    {
        var traits = string.Join(',', type.GetInterfaces().Select(i => i.ToString()).Order(StringComparer.Ordinal));
        yield return $"{type} {type.Attributes} : {type.BaseType} {traits} {Attributes(type)} {Limits(type.GetGenericArguments())}";
        foreach (var member in type.GetMembers(Declared).Where(IsVisible))
            yield return $"{type}.{Describe(member)} {Attributes(member)}";
    }

    private static string Describe(MemberInfo member) => member switch
    {
        FieldInfo { IsLiteral: true } constant => $"{constant} {constant.Attributes} = {constant.GetRawConstantValue()}",
        FieldInfo field => $"{field} {field.Attributes}",
        MethodInfo method => $"{method} {method.Attributes} {Parameters(method)} {Limits(method.GetGenericArguments())}",
        ConstructorInfo constructor => $"{constructor} {constructor.Attributes} {Parameters(constructor)}",
        _ => $"{member.MemberType} {member}",
    };

    private static bool IsVisible(MemberInfo member) => member switch
    {
        FieldInfo field => field.IsPublic || field.IsFamily || field.IsFamilyOrAssembly,
        MethodBase method => method.IsPublic || method.IsFamily || method.IsFamilyOrAssembly,
        _ => true,
    };

    private static string Parameters(MethodBase method) => string.Join(',', method.GetParameters().Select(p =>
        $"{p.Attributes} {p.Name}{(p.HasDefaultValue ? $" = {p.RawDefaultValue}" : "")} {Attributes(p)}"));

    private static string Limits(Type[] generics) => string.Join(',', generics.Where(g => g.IsGenericParameter).Select(g =>
        $"{g} {g.GenericParameterAttributes} {string.Join<Type>('&', g.GetGenericParameterConstraints())}"));

    private static string Attributes(ICustomAttributeProvider owner)
    {
        var found = owner switch
        {
            MemberInfo member => member.GetCustomAttributesData(),
            ParameterInfo parameter => parameter.GetCustomAttributesData(),
            _ => [],
        };
        return string.Join(' ', found.Select(a => a.ToString()).Order(StringComparer.Ordinal));
    }
}
