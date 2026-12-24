using UnityShim.Yaml;

namespace UnityEngine;

/// <summary>How far a bone's muscles go, in degrees.</summary>
public struct HumanLimit
{
    public bool useDefaultValues { get; set; }
    public Vector3 min { get; set; }
    public Vector3 max { get; set; }
    public Vector3 center { get; set; }
    public float axisLength { get; set; }
}

public struct HumanBone
{
    public HumanLimit limit;
    public string boneName { get; set; }
    public string humanName { get; set; }
}

public struct SkeletonBone
{
    public string name { get; set; }
    // Tools read it by reflection, as it isn't public in Unity either.
    internal string parentName;
    public Vector3 position { get; set; }
    public Quaternion rotation { get; set; }
    public Vector3 scale { get; set; }
}

/// <summary>Which bones make a skeleton a human, and its T-pose.</summary>
public struct HumanDescription
{
    public HumanBone[] human;
    public SkeletonBone[] skeleton;
    public float upperArmTwist { get; set; }
    public float lowerArmTwist { get; set; }
    public float upperLegTwist { get; set; }
    public float lowerLegTwist { get; set; }
    public float armStretch { get; set; }
    public float legStretch { get; set; }
    public float feetSpacing { get; set; }
    public bool hasTranslationDoF { get; set; }

    private static string InAsset(string key) => $"m_{char.ToUpperInvariant(key[0])}{key[1..]}";
    private static string InImportSettings(string key) => key;

    internal static HumanDescription FromAsset(YamlNode? saved) => Read(saved, InAsset);
    internal static HumanDescription FromImportSettings(YamlNode? saved) => Read(saved, InImportSettings);

    private static HumanDescription Read(YamlNode? saved, Func<string, string> key)
    {
        saved ??= YamlNode.Map();
        return new()
        {
            human = [.. (saved.Find(key("human"))?.Items ?? []).Select(b => ReadBone(b, key))],
            skeleton = [.. (saved.Find(key("skeleton"))?.Items ?? []).Select(b => new SkeletonBone
            {
                name = b.String(key("name")),
                parentName = b.String(key("parentName")),
                position = YamlValues.Vector3(b.Find(key("position"))),
                rotation = YamlValues.Quaternion(b.Find(key("rotation"))),
                scale = YamlValues.Vector3(b.Find(key("scale"))),
            })],
            upperArmTwist = saved.Float(key("armTwist"), 0.5f),
            lowerArmTwist = saved.Float(key("foreArmTwist"), 0.5f),
            upperLegTwist = saved.Float(key("upperLegTwist"), 0.5f),
            lowerLegTwist = saved.Float(key("legTwist"), 0.5f),
            armStretch = saved.Float(key("armStretch"), 0.05f),
            legStretch = saved.Float(key("legStretch"), 0.05f),
            feetSpacing = saved.Float(key("feetSpacing")),
            hasTranslationDoF = saved.Bool(key("hasTranslationDoF")),
        };
    }

    private static HumanBone ReadBone(YamlNode saved, Func<string, string> key)
    {
        var limit = saved.MapAt(key("limit"));
        return new()
        {
            boneName = saved.String(key("boneName")),
            humanName = saved.String(key("humanName")),
            limit = new()
            {
                useDefaultValues = !limit.Bool(key("modified")),
                min = YamlValues.Vector3(limit.Find(key("min"))),
                max = YamlValues.Vector3(limit.Find(key("max"))),
                center = YamlValues.Vector3(limit.Find(key("value"))),
                axisLength = limit.Float(key("length")),
            },
        };
    }
}

/// <summary>The names of the bones and muscles every human has.</summary>
public static class HumanTrait
{
    private static readonly string[] Fingers = ["Thumb", "Index", "Middle", "Ring", "Little"];
    private static readonly string[] Sides = ["Left", "Right"];

    /// <summary>Muscles in Unity's order, each bone's together.</summary>
    private static readonly (HumanBodyBones Bone, string Name)[] Muscles =
    [
        .. new[] { HumanBodyBones.Spine, HumanBodyBones.Chest, HumanBodyBones.UpperChest }
            .SelectMany(b => new[] { "Front-Back", "Left-Right", "Twist Left-Right" }.Select(m => (b, $"{b} {m}"))),
        .. new[] { HumanBodyBones.Neck, HumanBodyBones.Head }
            .SelectMany(b => new[] { "Nod Down-Up", "Tilt Left-Right", "Turn Left-Right" }.Select(m => (b, $"{b} {m}"))),
        .. Sides.SelectMany(s => new[] { "Eye Down-Up", "Eye In-Out" }.Select(m => (Bone(s, "Eye"), $"{s} {m}"))),
        (HumanBodyBones.Jaw, "Jaw Close"),
        (HumanBodyBones.Jaw, "Jaw Left-Right"),
        .. Sides.SelectMany(s => Limb(s,
            ("UpperLeg", "Upper Leg Front-Back"), ("UpperLeg", "Upper Leg In-Out"), ("UpperLeg", "Upper Leg Twist In-Out"),
            ("LowerLeg", "Lower Leg Stretch"), ("LowerLeg", "Lower Leg Twist In-Out"),
            ("Foot", "Foot Up-Down"), ("Foot", "Foot Twist In-Out"), ("Toes", "Toes Up-Down"))),
        .. Sides.SelectMany(s => Limb(s,
            ("Shoulder", "Shoulder Down-Up"), ("Shoulder", "Shoulder Front-Back"),
            ("UpperArm", "Arm Down-Up"), ("UpperArm", "Arm Front-Back"), ("UpperArm", "Arm Twist In-Out"),
            ("LowerArm", "Forearm Stretch"), ("LowerArm", "Forearm Twist In-Out"),
            ("Hand", "Hand Down-Up"), ("Hand", "Hand In-Out"))),
        .. Sides.SelectMany(s => Fingers.SelectMany(f => Limb(s,
            ($"{f}Proximal", $"{f} 1 Stretched"), ($"{f}Proximal", $"{f} Spread"),
            ($"{f}Intermediate", $"{f} 2 Stretched"), ($"{f}Distal", $"{f} 3 Stretched")))),
    ];

    private static HumanBodyBones Bone(string side, string part) => Enum.Parse<HumanBodyBones>(side + part);
    private static IEnumerable<(HumanBodyBones, string)> Limb(string side, params (string Part, string Muscle)[] muscles) =>
        muscles.Select(m => (Bone(side, m.Part), $"{side} {m.Muscle}"));

    public static int MuscleCount => Muscles.Length;
    public static string[] MuscleName => Array.ConvertAll(Muscles, m => m.Name);
    public static int BoneFromMuscle(int muscle) =>
        muscle >= 0 && muscle < Muscles.Length ? (int)Muscles[muscle].Bone : -1;

    public static int BoneCount => (int)HumanBodyBones.LastBone;
    public static string[] BoneName { get; } =
        Enumerable.Range(0, BoneCount).Select(b => NameOf((HumanBodyBones)b)).ToArray();

    /// <summary>Only names of finger bones have spaces.</summary>
    private static string NameOf(HumanBodyBones bone)
    {
        var name = bone.ToString();
        return Fingers.FirstOrDefault(f => name.Contains(f, StringComparison.Ordinal)) is { } finger
            ? name.Replace(finger, $" {finger} ", StringComparison.Ordinal)
            : name;
    }
}

public static class AvatarBuilder
{
    /// <summary>Finds the described bones below <paramref name="root"/> by their names.</summary>
    public static Avatar BuildHumanAvatar(GameObject root, HumanDescription description) =>
        Avatar.Made(UnityShim.Assets.GraphicsCard.BuildAvatar(root.transform, description), root.name);

    public static Avatar BuildGenericAvatar(GameObject root, string rootMotionTransformName) =>
        Avatar.Made(UnityShim.Assets.GraphicsCard.BuildAvatar(root.transform, null), root.name);
}
