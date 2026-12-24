using System.Buffers.Binary;
using UnityShim.Yaml;

namespace UnityShim.Assets;

/// <summary>An Avatar's lists of whole numbers, which YAML has as one text of little-endian hex.</summary>
internal static class PackedLists
{
    private const string BoneHashes = "m_ID", BoneHashesOfAll = "m_SkeletonNameIDArray";
    private const int HexDigits = 2 * sizeof(int);

    private static readonly HashSet<string> Names = new(StringComparer.Ordinal)
    {
        BoneHashes, BoneHashesOfAll, "m_HumanBoneIndex", "m_HandBoneIndex", "m_HumanSkeletonIndexArray",
        "m_HumanSkeletonReverseIndexArray", "m_RootMotionSkeletonIndexArray",
    };

    public static void Unpack(YamlNode avatar) => Replace(avatar, YamlKind.Scalar, (name, packed) =>
    {
        var list = YamlNode.Sequence();
        var bytes = Convert.FromHexString(packed.Text.AsSpan(0, packed.Text.Length / HexDigits * HexDigits));
        for (var at = 0; at < bytes.Length; at += sizeof(int))
        {
            var number = BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(at));
            list.Items.Add(YamlNode.Scalar(name is BoneHashes or BoneHashesOfAll ? number : unchecked((int)number)));
        }
        return list;
    });

    public static void Pack(YamlNode avatar) => Replace(avatar, YamlKind.Sequence, (_, list) =>
    {
        var bytes = new byte[list.Items.Count * sizeof(int)];
        for (var i = 0; i < list.Items.Count; i++)
            BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(i * sizeof(int)), unchecked((uint)list.Items[i].AsLong()));
        return YamlNode.Scalar(Convert.ToHexStringLower(bytes));
    });

    private static void Replace(YamlNode map, YamlKind from, Func<string, YamlNode, YamlNode> convert)
    {
        for (var i = 0; i < map.Entries.Count; i++)
        {
            var (name, value) = map.Entries[i];
            if (value.Kind == from && Names.Contains(name))
                map.Entries[i] = new(name, convert(name, value));
            else if (value.Kind == YamlKind.Map)
                Replace(value, from, convert);
        }
    }
}
