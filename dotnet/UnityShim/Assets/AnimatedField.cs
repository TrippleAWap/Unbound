using System.Text.RegularExpressions;
using UnityEditor;
using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>The fields clips move, by the names their curves have.</summary>
internal static partial class AnimatedField
{
    private const string ShapePrefix = "blendShape.", MaterialPrefix = "material.", ActiveField = "m_IsActive";

    [GeneratedRegex(@"^(?<list>.+)\.Array\.data\[(?<index>\d+)\](\.(?<rest>.+))?$")]
    private static partial Regex ListItem();

    public static float? ReadFloat(GameObject root, EditorCurveBinding binding)
    {
        var (target, field) = (AnimationUtility.GetAnimatedObject(root, binding), binding.propertyName);
        if (target == null)
            return null;
        if (target is Transform transform)
            return ReadTransform(transform, field);
        if (target is SkinnedMeshRenderer skin && field.StartsWith(ShapePrefix, StringComparison.Ordinal))
            return ShapeOf(skin, field) is >= 0 and var shape ? skin.GetBlendShapeWeight(shape) : null;
        if (target is Renderer renderer && field.StartsWith(MaterialPrefix, StringComparison.Ordinal))
            return ReadMaterial(renderer, field[MaterialPrefix.Length..]);
        return NodeAt(target, field) is { Kind: YamlKind.Scalar } found ? found.AsFloat() : null;
    }

    public static bool TryReadReference(GameObject root, EditorCurveBinding binding, out Object? value)
    {
        value = null;
        if (AnimationUtility.GetAnimatedObject(root, binding) is not { } target || NodeAt(target, binding.propertyName) is not { } found)
            return false;
        value = target.Resolve<Object>(found);
        return true;
    }

    /// <summary>Puts an object into the state a clip has it in at a time. Materials keep theirs: Unity
    /// changes only how they are drawn.</summary>
    public static void Pose(GameObject root, AnimationClip clip, float time)
    {
        foreach (var binding in AnimationUtility.GetCurveBindings(clip))
            if (AnimationUtility.GetAnimatedObject(root, binding) is { } target
                && AnimationUtility.GetEditorCurve(clip, binding) is { } curve)
                Write(target, binding.propertyName, curve.Evaluate(time));
        foreach (var binding in AnimationUtility.GetObjectReferenceCurveBindings(clip))
            if (AnimationUtility.GetAnimatedObject(root, binding) is { } target
                && AnimationUtility.GetObjectReferenceCurve(clip, binding) is { Length: > 0 } keys)
                WriteReference(target, binding.propertyName, (keys.LastOrDefault(k => k.time <= time) is { value: not null } key ? key : keys[0]).value);
    }

    private static void Write(Object target, string field, float value)
    {
        switch (target)
        {
            case Transform transform:
                WriteTransform(transform, field, value);
                return;
            case SkinnedMeshRenderer skin when field.StartsWith(ShapePrefix, StringComparison.Ordinal):
                if (ShapeOf(skin, field) is >= 0 and var shape)
                    skin.SetBlendShapeWeight(shape, value);
                return;
            case GameObject owner when field == ActiveField:
                owner.SetActive(value != 0);
                return;
        }
        if (NodeAt(target, field) is not { Kind: YamlKind.Scalar } found)
            return;
        found.Text = YamlNode.Scalar(value).Text;
        target.MarkDirty();
        (target as IScript)?.ReadFields();
    }

    private static void WriteReference(Object target, string field, Object? value)
    {
        if (NodeAt(target, field) is not { Kind: YamlKind.Map } found)
            return;
        found.Entries.Clear();
        found.Target = value == null ? YamlNode.NoTarget : value;
        target.MarkDirty();
        (target as IScript)?.ReadFields();
    }

    private static int ShapeOf(SkinnedMeshRenderer skin, string field) =>
        skin.sharedMesh?.GetBlendShapeIndex(field[ShapePrefix.Length..]) ?? -1;

    private static YamlNode? NodeAt(Object target, string field)
    {
        (target as IScript)?.WriteFields();
        return NodeAt(target.Node, field);
    }

    private static YamlNode? NodeAt(YamlNode? node, string field)
    {
        if (ListItem().Match(field) is not { Success: true } item)
            return node?.FindPath(field);
        var items = NodeAt(node, item.Groups["list"].Value)?.Items;
        var found = items?.ElementAtOrDefault(int.Parse(item.Groups["index"].Value));
        return item.Groups["rest"] is { Success: true } rest ? NodeAt(found, rest.Value) : found;
    }

    private static float? ReadMaterial(Renderer renderer, string field)
    {
        var (name, part) = field.Length > 2 && field[^2] == '.' ? (field[..^2], "xyzwrgba".IndexOf(field[^1]) % 4) : (field, -1);
        var isPlacement = part >= 0 && name.EndsWith("_ST", StringComparison.Ordinal);
        foreach (var material in renderer.sharedMaterials)
        {
            if (material == null)
                continue;
            if (part < 0 && material.HasProperty(name))
                return material.GetFloat(name);
            if (part >= 0 && material.HasProperty(name))
                return material.GetVector(name)[part];
            if (!isPlacement || name[..^3] is not { } texture || !material.HasProperty(texture))
                continue;
            var (scale, offset) = (material.GetTextureScale(texture), material.GetTextureOffset(texture));
            return new Vector4(scale.x, scale.y, offset.x, offset.y)[part];
        }
        return null;
    }

    private static float? ReadTransform(Transform t, string field)
    {
        var part = "xyzw".IndexOf(field[^1]);
        if (part < 0 || field.Length < 2)
            return null;
        var rotation = t.localRotation;
        return field[..^2] switch
        {
            "m_LocalPosition" => t.localPosition[part],
            "m_LocalScale" => t.localScale[part],
            "m_LocalRotation" => new Vector4(rotation.x, rotation.y, rotation.z, rotation.w)[part],
            "localEulerAnglesRaw" or "localEulerAngles" or "localEulerAnglesBaked" => t.localEulerAngles[part],
            _ => null,
        };
    }

    private static void WriteTransform(Transform t, string field, float value)
    {
        var part = "xyzw".IndexOf(field[^1]);
        if (part < 0 || field.Length < 2)
            return;
        switch (field[..^2])
        {
            case "m_LocalPosition":
                t.localPosition = With(t.localPosition);
                break;
            case "m_LocalScale":
                t.localScale = With(t.localScale);
                break;
            case "m_LocalRotation":
                var q = t.localRotation;
                var turned = new Vector4(q.x, q.y, q.z, q.w) { [part] = value };
                t.localRotation = new(turned.x, turned.y, turned.z, turned.w);
                break;
            case "localEulerAnglesRaw" or "localEulerAngles" or "localEulerAnglesBaked":
                t.localEulerAngles = With(t.localEulerAngles);
                break;
        }

        Vector3 With(Vector3 vector)
        {
            vector[part] = value;
            return vector;
        }
    }
}
