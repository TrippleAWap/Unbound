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

    /// <summary>Bone names by the part of the body they are, from the avatar itself or from how its
    /// model is imported.</summary>
    private Dictionary<string, string> Bones => bones ??= ReadBones();

    public bool isHuman => Bones.Count > 0;
    public bool isValid => true;

    internal string? BoneOf(HumanBodyBones bone) => Bones.GetValueOrDefault(bone.ToString());

    private Dictionary<string, string> ReadBones()
    {
        var read = new Dictionary<string, string>(StringComparer.Ordinal);
        var own = Node.FindPath("m_HumanDescription.m_Human");
        foreach (var bone in (own ?? ImportedBones())?.Items ?? [])
        {
            var (part, name) = own is null
                ? (bone.String("humanName"), bone.String("boneName"))
                : (bone.String("m_HumanName"), bone.String("m_BoneName"));
            read[part.Replace(" ", "", StringComparison.Ordinal)] = name;
        }
        return read;
    }

    private YamlNode? ImportedBones() =>
        File is { IsNative: false } model && VirtualFiles.Exists(model.Path + ".meta")
            ? YamlReader.ReadMap(VirtualFiles.ReadText(model.Path + ".meta")).FindPath("ModelImporter.humanDescription.human")
            : null;
}
