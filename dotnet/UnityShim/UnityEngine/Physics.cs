using UnityShim.Yaml;

namespace UnityEngine;

public class Rigidbody : Component
{
    public bool isKinematic
    {
        get => Node.Bool("m_IsKinematic");
        set => SetField("m_IsKinematic", YamlNode.Scalar(value));
    }
    public bool useGravity
    {
        get => Node.Bool("m_UseGravity");
        set => SetField("m_UseGravity", YamlNode.Scalar(value));
    }
}

public class Collider : Component
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Enabled", YamlNode.Scalar(1));
        return made;
    }

    public bool enabled
    {
        get => Node.Bool("m_Enabled");
        set => SetField("m_Enabled", YamlNode.Scalar(value));
    }
    public bool isTrigger
    {
        get => Node.Bool("m_IsTrigger");
        set => SetField("m_IsTrigger", YamlNode.Scalar(value));
    }
}

public class BoxCollider : Collider
{
    public Vector3 center
    {
        get => YamlValues.Vector3(Node.Find("m_Center"));
        set => SetField("m_Center", YamlValues.Of(value));
    }
    public Vector3 size
    {
        get => YamlValues.Vector3(Node.Find("m_Size"));
        set => SetField("m_Size", YamlValues.Of(value));
    }
}

public class SphereCollider : Collider
{
    public Vector3 center
    {
        get => YamlValues.Vector3(Node.Find("m_Center"));
        set => SetField("m_Center", YamlValues.Of(value));
    }
    public float radius
    {
        get => Node.Float("m_Radius");
        set => SetField("m_Radius", YamlNode.Scalar(value));
    }
}

public class CapsuleCollider : Collider
{
    public Vector3 center
    {
        get => YamlValues.Vector3(Node.Find("m_Center"));
        set => SetField("m_Center", YamlValues.Of(value));
    }
    public float radius
    {
        get => Node.Float("m_Radius");
        set => SetField("m_Radius", YamlNode.Scalar(value));
    }
    public float height
    {
        get => Node.Float("m_Height");
        set => SetField("m_Height", YamlNode.Scalar(value));
    }
    public int direction
    {
        get => Node.Int("m_Direction");
        set => SetField("m_Direction", YamlNode.Scalar(value));
    }
}

public class MeshCollider : Collider
{
    public Mesh? sharedMesh
    {
        get => GetReference<Mesh>("m_Mesh");
        set => SetReference("m_Mesh", value);
    }
}

public class TerrainCollider : Collider { }
public class WheelCollider : Collider { }

public class Joint : Component
{
    public Rigidbody? connectedBody
    {
        get => GetReference<Rigidbody>("m_ConnectedBody");
        set => SetReference("m_ConnectedBody", value);
    }
}
public class CharacterJoint : Joint { }
public class ConfigurableJoint : Joint { }
public class FixedJoint : Joint { }
public class HingeJoint : Joint { }
public class SpringJoint : Joint { }

public struct ClothSphereColliderPair(SphereCollider? first, SphereCollider? second)
{
    public ClothSphereColliderPair(SphereCollider? only) : this(only, null) { }
    public SphereCollider? first { get; set; } = first;
    public SphereCollider? second { get; set; } = second;
}

public class Cloth : Component
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Enabled", YamlNode.Scalar(1));
        return made;
    }

    public bool enabled
    {
        get => Node.Bool("m_Enabled");
        set => SetField("m_Enabled", YamlNode.Scalar(value));
    }

    public CapsuleCollider?[] capsuleColliders
    {
        get => Node.SequenceAt("m_CapsuleColliders").Items.Select(c => Resolve<CapsuleCollider>(c)).ToArray();
        set
        {
            var list = YamlNode.Sequence();
            foreach (var collider in value)
                list.Items.Add(YamlNode.Reference(collider));
            SetField("m_CapsuleColliders", list);
        }
    }

    public ClothSphereColliderPair[] sphereColliders
    {
        get => Node.SequenceAt("m_SphereColliders").Items
            .Select(p => new ClothSphereColliderPair(Resolve<SphereCollider>(p.Find("first")), Resolve<SphereCollider>(p.Find("second"))))
            .ToArray();
        set
        {
            var list = YamlNode.Sequence();
            foreach (var pair in value)
            {
                var saved = YamlNode.Map();
                saved.Add("first", YamlNode.Reference(pair.first));
                saved.Add("second", YamlNode.Reference(pair.second));
                list.Items.Add(saved);
            }
            SetField("m_SphereColliders", list);
        }
    }
}
