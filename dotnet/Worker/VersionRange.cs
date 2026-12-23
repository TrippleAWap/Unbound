namespace UnboundTools;

/// <summary>Unity's notation: <c>1.2</c> is "that or later", <c>[1.0,2.0)</c> a range.</summary>
internal static class VersionRange
{
    public static bool Contains(string range, string version)
    {
        range = range.Replace(" ", "", StringComparison.Ordinal);
        if (range.Length == 0)
            return true;
        if (range[0] is not ('[' or '('))
            return Compare(version, range) >= 0;
        var parts = range[1..^1].Split(',');
        if (parts.Length == 1)
            return Compare(version, parts[0]) == 0;
        return IsPast(parts[0], range[0] == '[', bound => Compare(version, bound))
            && IsPast(parts[1], range[^1] == ']', bound => Compare(bound, version));
    }

    private static bool IsPast(string bound, bool isIncluded, Func<string, int> compare) =>
        bound.Length == 0 || compare(bound) is var order && (isIncluded ? order >= 0 : order > 0);

    private static int Compare(string a, string b)
    {
        var (left, right) = (Numbers(a), Numbers(b));
        for (var i = 0; i < left.Length; i++)
            if (left[i] != right[i])
                return left[i].CompareTo(right[i]);
        // A pre-release comes before its release.
        return b.Contains('-', StringComparison.Ordinal).CompareTo(a.Contains('-', StringComparison.Ordinal));
    }

    private static int[] Numbers(string version)
    {
        var numbers = new int[3];
        var parts = version.Split('-', '+')[0].Split('.');
        for (var i = 0; i < Math.Min(numbers.Length, parts.Length); i++)
            _ = int.TryParse(parts[i], out numbers[i]);
        return numbers;
    }
}
