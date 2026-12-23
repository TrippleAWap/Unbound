using System.Buffers.Binary;
using UnityShim.Yaml;

namespace UnityEngine;

public enum AvatarMaskBodyPart
{
    Root, Body, Head, LeftLeg, RightLeg, LeftArm, RightArm, LeftFingers, RightFingers, LeftFootIK, RightFootIK,
    LeftHandIK, RightHandIK, LastBodyPart,
}

public class AvatarMask : Object
{
    private const int BytesPerPart = sizeof(int);

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Mask", YamlNode.Scalar(string.Concat(Enumerable.Repeat("01000000", (int)AvatarMaskBodyPart.LastBodyPart))));
        made.Add("m_Elements", YamlNode.Sequence());
        return made;
    }

    private byte[] Parts => Convert.FromHexString(Node.String("m_Mask"));

    public bool GetHumanoidBodyPartActive(AvatarMaskBodyPart part)
    {
        var (parts, start) = (Parts, (int)part * BytesPerPart);
        return start >= parts.Length || BinaryPrimitives.ReadInt32LittleEndian(parts.AsSpan(start)) != 0;
    }

    public void SetHumanoidBodyPartActive(AvatarMaskBodyPart part, bool value)
    {
        var parts = Parts;
        BinaryPrimitives.WriteInt32LittleEndian(parts.AsSpan((int)part * BytesPerPart), value ? 1 : 0);
        SetField("m_Mask", YamlNode.Scalar(Convert.ToHexStringLower(parts)));
    }

    private List<YamlNode> Elements => Node.SequenceAt("m_Elements").Items;

    public int transformCount
    {
        get => Elements.Count;
        set
        {
            if (Elements.Count > value)
                Elements.RemoveRange(value, Elements.Count - value);
            while (Elements.Count < value)
                Elements.Add(Element("", false));
            MarkDirty();
        }
    }

    private static YamlNode Element(string path, bool isActive)
    {
        var element = YamlNode.Map();
        element.Add("m_Path", YamlNode.Scalar(path));
        element.Add("m_Weight", YamlNode.Scalar(isActive));
        return element;
    }

    public string GetTransformPath(int index) => Elements[index].String("m_Path");
    public void SetTransformPath(int index, string path)
    {
        Elements[index].Set("m_Path", YamlNode.Scalar(path));
        MarkDirty();
    }
    public bool GetTransformActive(int index) => Elements[index].Float("m_Weight") > 0.5f;
    public void SetTransformActive(int index, bool value)
    {
        Elements[index].Set("m_Weight", YamlNode.Scalar(value));
        MarkDirty();
    }

    public void AddTransformPath(Transform transform) => AddTransformPath(transform, true);
    public void AddTransformPath(Transform transform, bool recursive)
    {
        Add(transform, "");
        void Add(Transform at, string path)
        {
            Elements.Add(Element(path, true));
            if (recursive)
                foreach (Transform child in at)
                    Add(child, path.Length == 0 ? child.name : $"{path}/{child.name}");
        }
        MarkDirty();
    }
}
