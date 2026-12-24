using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

public enum HumanBodyBones
{
    Hips, LeftUpperLeg, RightUpperLeg, LeftLowerLeg, RightLowerLeg, LeftFoot, RightFoot, Spine, Chest, Neck, Head,
    LeftShoulder, RightShoulder, LeftUpperArm, RightUpperArm, LeftLowerArm, RightLowerArm, LeftHand, RightHand,
    LeftToes, RightToes, LeftEye, RightEye, Jaw,
    LeftThumbProximal, LeftThumbIntermediate, LeftThumbDistal, LeftIndexProximal, LeftIndexIntermediate, LeftIndexDistal,
    LeftMiddleProximal, LeftMiddleIntermediate, LeftMiddleDistal, LeftRingProximal, LeftRingIntermediate, LeftRingDistal,
    LeftLittleProximal, LeftLittleIntermediate, LeftLittleDistal,
    RightThumbProximal, RightThumbIntermediate, RightThumbDistal, RightIndexProximal, RightIndexIntermediate, RightIndexDistal,
    RightMiddleProximal, RightMiddleIntermediate, RightMiddleDistal, RightRingProximal, RightRingIntermediate, RightRingDistal,
    RightLittleProximal, RightLittleIntermediate, RightLittleDistal,
    UpperChest, LastBone,
}

public class Avatar : Object
{
    private Dictionary<string, string>? bones;

    /// <summary>Bone names by the part of the body they are.</summary>
    private Dictionary<string, string> Bones => bones ??= ReadBones();
    internal void ForgetBones() => bones = null;

    public bool isHuman => Bones.Count > 0;
    public bool isValid { get; private set; } = true;

    internal string? BoneOf(HumanBodyBones bone) => Bones.GetValueOrDefault(bone.ToString());

    /// <summary>From the avatar itself or from how its model is imported.</summary>
    public HumanDescription humanDescription =>
        Node.Find("m_HumanDescription") is { } own ? HumanDescription.FromAsset(own)
        : File is { IsNative: false } model && VirtualFiles.Exists(model.Path + ".meta")
            ? HumanDescription.FromImportSettings(
                YamlReader.ReadMap(VirtualFiles.ReadText(model.Path + ".meta")).FindPath("ModelImporter.humanDescription"))
        : HumanDescription.FromAsset(null);

    private Dictionary<string, string> ReadBones()
    {
        var read = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var bone in humanDescription.human)
            read[bone.humanName.Replace(" ", "", StringComparison.Ordinal)] = bone.boneName;
        return read;
    }

    /// <summary>An avatar with the fields of <paramref name="content"/>, or an invalid one without any.</summary>
    internal static Avatar Made(YamlNode? content, string name)
    {
        var made = new Avatar { name = name, isValid = content is not null };
        foreach (var (key, value) in content?.Entries ?? [])
            if (key != "m_Name")
                made.Node.Set(key, value);
        return made;
    }
}
