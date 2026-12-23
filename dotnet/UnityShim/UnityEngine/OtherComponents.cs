using UnityShim.Yaml;

namespace UnityEngine
{
    public class Camera : Behaviour { }
    public class Light : Behaviour { }
    public class AudioSource : Behaviour { }
    public class AudioClip : Object { }
    public class ParticleSystem : Component { }
    public class Rigidbody : Component { }
    public class Cloth : Component { }
    public class Collider : Component
    {
        public bool enabled
        {
            get => Node.Bool("m_Enabled");
            set => SetField("m_Enabled", YamlNode.Scalar(value));
        }
    }
    public class BoxCollider : Collider { }
    public class SphereCollider : Collider { }
    public class CapsuleCollider : Collider { }
    public class MeshCollider : Collider { }
    public class AvatarMask : Object { }

    public class Font : Object { }

    public class TextAsset(string? own) : Object
    {
        public TextAsset() : this(null) { }
        public byte[] bytes => own is not null ? System.Text.Encoding.UTF8.GetBytes(own)
            : File is { } file ? UnityShim.Assets.VirtualFiles.Read(file.Path) : [];
        public string text => own ?? (File is { } file ? UnityShim.Assets.VirtualFiles.ReadText(file.Path) : "");
        public override string ToString() => text;
    }

    public class Animator : Behaviour
    {
        /// <summary>CRC-32 of the name, as controllers are built with.</summary>
        public static int StringToHash(string name)
        {
            var crc = uint.MaxValue;
            foreach (var b in System.Text.Encoding.UTF8.GetBytes(name))
            {
                crc ^= b;
                for (var bit = 0; bit < 8; bit++)
                    crc = (crc & 1) != 0 ? crc >> 1 ^ 0xEDB88320 : crc >> 1;
            }
            return unchecked((int)~crc);
        }

        public RuntimeAnimatorController? runtimeAnimatorController
        {
            get => GetReference<RuntimeAnimatorController>("m_Controller");
            set => SetReference("m_Controller", value);
        }
        public Avatar? avatar
        {
            get => GetReference<Avatar>("m_Avatar");
            set => SetReference("m_Avatar", value);
        }

        public bool isHuman => avatar?.isHuman == true;
        public Transform? GetBoneTransform(HumanBodyBones bone) =>
            avatar?.BoneOf(bone) is { } wanted
                ? GetComponentsInChildren<Transform>(true).FirstOrDefault(t => t.name == wanted)
                : null;
    }

    public class StateMachineBehaviour : ScriptableObject { }
}

namespace UnityEngine.Animations
{
    public interface IConstraint
    {
        bool constraintActive { get; set; }
        float weight { get; set; }
    }

    public class ConstraintBehaviour : Behaviour, IConstraint
    {
        public bool constraintActive
        {
            get => Node.Bool("m_Active");
            set => SetField("m_Active", YamlNode.Scalar(value));
        }
        public float weight
        {
            get => Node.Float("m_Weight", 1);
            set => SetField("m_Weight", YamlNode.Scalar(value));
        }
    }

    public class ParentConstraint : ConstraintBehaviour { }
    public class PositionConstraint : ConstraintBehaviour { }
    public class RotationConstraint : ConstraintBehaviour { }
    public class ScaleConstraint : ConstraintBehaviour { }
    public class AimConstraint : ConstraintBehaviour { }
    public class LookAtConstraint : ConstraintBehaviour { }
}
