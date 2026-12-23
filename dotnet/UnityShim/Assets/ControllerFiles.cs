using UnityEditor.Animations;
using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>Brings all that an animator controller consists of into its own file, the only place the
/// importer looks for it. Tools spread it over several.</summary>
internal sealed class ControllerFiles
{
    private readonly HashSet<Object> placed = new(ReferenceEqualityComparer.Instance);

    public void Gather(AnimatorController controller, AssetFile file)
    {
        // What two controllers share is copied for the second.
        var copies = new Dictionary<Object, Object>(ReferenceEqualityComparer.Instance);
        var unread = new Stack<Object>([controller]);
        while (unread.TryPop(out var owner))
            foreach (var reference in ReferencesIn(owner.Node))
            {
                if (reference.Target is not Object part || !IsPart(part) || part.File is { IsMade: false })
                    continue;
                if (copies.TryGetValue(part, out var copy))
                {
                    reference.Target = copy;
                    continue;
                }
                if (!placed.Add(part))
                {
                    if (part.File == file)
                        continue;
                    copy = Object.Instantiate(part);
                    copies[part] = copy;
                    placed.Add(copy);
                    reference.Target = part = copy;
                }
                if (part.File != file)
                    file.Add(part);
                unread.Push(part);
            }
    }

    private static bool IsPart(Object target) =>
        target is AnimatorStateMachine or AnimatorState or AnimatorTransitionBase or BlendTree or StateMachineBehaviour;

    private static IEnumerable<YamlNode> ReferencesIn(YamlNode node)
    {
        if (node.IsUnread)
            return [];
        return node.Kind switch
        {
            YamlKind.Sequence => node.Items.SelectMany(ReferencesIn),
            YamlKind.Map when node.Target is not null => [node],
            YamlKind.Map => node.Entries.SelectMany(e => ReferencesIn(e.Value)),
            _ => [],
        };
    }
}
