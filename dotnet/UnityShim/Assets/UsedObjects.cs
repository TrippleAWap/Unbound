using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>What the avatar still uses of all that tools made. They copy every clip before they know
/// which will change, and a dancer has a gigabyte of clips.</summary>
internal sealed class UsedObjects
{
    private readonly HashSet<Object> used = new(ReferenceEqualityComparer.Instance);
    private readonly Stack<Object> unread = new();

    public UsedObjects(IEnumerable<Object> changed)
    {
        foreach (var target in changed)
            Read(target);
        while (unread.TryPop(out var target))
            Read(target);
    }

    /// <summary>Those that tools made, in the order they were met.</summary>
    public IEnumerable<Object> All => used;

    public bool Contains(Object target) => used.Contains(target);

    private void Read(Object target)
    {
        (target as IScript)?.WriteFields();
        Read(target.Node, target);
    }

    private void Read(YamlNode node, Object owner)
    {
        if (node.IsUnread)
            return;
        switch (node.Kind)
        {
            case YamlKind.Sequence:
                foreach (var item in node.Items)
                    Read(item, owner);
                break;
            case YamlKind.Map when TargetOf(node, owner) is { } target:
                if ((target as AnimationClip)?.UnchangedOriginal is { } original)
                    node.Target = target = original;
                if (target.File is null or { IsMade: true } && used.Add(target))
                    unread.Push(target);
                break;
            case YamlKind.Map when node.Target is null:
                foreach (var (_, value) in node.Entries)
                    Read(value, owner);
                break;
        }
    }

    private static Object? TargetOf(YamlNode node, Object owner)
    {
        // Assets that nothing asked for so far are the avatar's own, and stay unopened.
        if (node.Target is null && (node.Find("fileID") is null || node.String("guid").Length > 0))
            return null;
        return owner.Resolve(node, typeof(Object));
    }
}
