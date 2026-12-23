using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

/// <summary>Copies objects; what a copy refers to among the copied becomes the copy's.</summary>
internal static class Cloning
{
    public static Object Clone(Object original)
    {
        var root = original switch
        {
            GameObject o => o,
            Component c => c.gameObject,
            _ => null,
        };
        var copies = new Dictionary<Object, Object>(ReferenceEqualityComparer.Instance);
        if (root is null)
            Copy(original, copies);
        else
            CopyHierarchy(root, copies);
        foreach (var copy in copies.Values)
        {
            Redirect(copy.Node, copy, copies);
            (copy as IScript)?.ReadFields();
        }
        if (root is not null)
        {
            var copiedRoot = (GameObject)copies[root];
            copiedRoot.transform.SetField("m_Father", YamlNode.Reference(null));
            Enter(copiedRoot);
            copiedRoot.name = root.name + "(Clone)";
        }
        else if (original is not Component)
            copies[original].name = original.name;
        return copies[original];
    }

    private static void CopyHierarchy(GameObject from, Dictionary<Object, Object> copies)
    {
        Copy(from, copies);
        foreach (var component in from.GetComponents<Component>())
            Copy(component, copies);
        foreach (Transform child in from.transform)
            CopyHierarchy(child.gameObject, copies);
    }

    private static void Copy(Object from, Dictionary<Object, Object> copies)
    {
        (from as IScript)?.WriteFields();
        // References have to lead to objects before they are copied out of their file.
        FindTargets(from.Node, from);
        var made = from is IScript
            ? Scripts.Construct(from.GetType())
            : (Object)System.Runtime.CompilerServices.RuntimeHelpers.GetUninitializedObject(from.GetType());
        made.Bind(from.ClassId, from.Node.Clone(), null, 0);
        if (from is Shader source)
            ((Shader)made).CopyFrom(source);
        copies[from] = made;
    }

    private static void FindTargets(YamlNode node, Object owner)
    {
        if (node.Kind == YamlKind.Sequence)
            foreach (var item in node.Items)
                FindTargets(item, owner);
        else if (node.Kind == YamlKind.Map && node.Find("fileID") is not null)
            owner.Resolve(node, typeof(Object));
        else if (node.Kind == YamlKind.Map)
            foreach (var (_, value) in node.Entries)
                FindTargets(value, owner);
    }

    private static void Redirect(YamlNode node, Object owner, Dictionary<Object, Object> copies)
    {
        if (node.Kind == YamlKind.Sequence)
            foreach (var item in node.Items)
                Redirect(item, owner, copies);
        else if (node.Target is Object target)
            node.Target = copies.GetValueOrDefault(target, target);
        else if (node.Kind == YamlKind.Map)
            foreach (var (_, value) in node.Entries)
                Redirect(value, owner, copies);
    }

    /// <summary>Puts a hierarchy into the scene's file.</summary>
    private static void Enter(GameObject target)
    {
        SceneManagement.SceneManager.Scene.Add(target);
        foreach (var component in target.GetComponents<Component>())
            SceneManagement.SceneManager.Scene.Add(component);
        foreach (Transform child in target.transform)
            Enter(child.gameObject);
    }
}
