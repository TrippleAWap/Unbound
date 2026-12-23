using UnityShim.Yaml;

namespace UnityEngine
{
    public class Camera : Behaviour
    {
        public delegate void CameraCallback(Camera camera);
        /// <summary>Never called: nothing is drawn.</summary>
        public static CameraCallback? onPreCull { get; set; }
        public static CameraCallback? onPreRender { get; set; }
        public static CameraCallback? onPostRender { get; set; }
        public RenderTexture? targetTexture
        {
            get => GetReference<RenderTexture>("m_TargetTexture");
            set => SetReference("m_TargetTexture", value);
        }
    }

    public class Light : Behaviour { }
    public class CanvasRenderer : Component { }
    public class OcclusionArea : Component { }
    public class OcclusionPortal : Component { }
    public class Rigidbody2D : Component { }
    public class TextMesh : Component { }
    public class Tree : Component { }
    public class WindZone : Component { }
    public class LODGroup : Component
    {
        public bool enabled
        {
            get => Node.Int("m_Enabled") != 0;
            set => SetField("m_Enabled", YamlNode.Scalar(value));
        }
    }
    public class LensFlare : Behaviour { }
    public class FlareLayer : Behaviour { }
    public class AudioListener : Behaviour { }
    public class AudioClip : Object { }
    public class AudioSource : Behaviour
    {
        public AudioClip? clip
        {
            get => GetReference<AudioClip>("m_audioClip");
            set => SetReference("m_audioClip", value);
        }
    }

    /// <summary>Plays legacy clips, without a controller.</summary>
    public class Animation : Behaviour
    {
        public AnimationClip? clip
        {
            get => GetReference<AnimationClip>("m_Animation");
            set => SetReference("m_Animation", value);
        }
        public bool playAutomatically
        {
            get => Node.Bool("m_PlayAutomatically");
            set => SetField("m_PlayAutomatically", YamlNode.Scalar(value));
        }
    }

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

        /// <summary>Where the avatar's bones hang: the animator's own object.</summary>
        public Transform avatarRoot => transform;
        private void Rebind(bool writeDefaultValues) { }
        public void Rebind() { }

        public bool isHuman => avatar?.isHuman == true;
        public Transform? GetBoneTransform(HumanBodyBones bone) =>
            avatar?.BoneOf(bone) is { } wanted
                ? GetComponentsInChildren<Transform>(true).FirstOrDefault(t => t.name == wanted)
                : null;
    }

    public class StateMachineBehaviour : ScriptableObject { }
}
