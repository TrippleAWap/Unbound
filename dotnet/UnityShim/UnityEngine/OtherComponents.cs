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
        public static void SetupCurrent(Camera? camera) { }
        public RenderTexture? targetTexture
        {
            get => GetReference<RenderTexture>("m_TargetTexture");
            set => SetReference("m_TargetTexture", value);
        }
    }

    public enum LightType { Spot, Directional, Point, Area, Rectangle = 3, Disc }
    public enum LightShadows { None, Hard, Soft }
    public enum LightRenderMode { Auto, ForcePixel, ForceVertex }

    public class Light : Behaviour
    {
        private protected override YamlNode NewNode()
        {
            var made = base.NewNode();
            made.Add("serializedVersion", YamlNode.Scalar(10));
            made.Add("m_Type", YamlNode.Scalar((int)LightType.Point));
            made.Add("m_Color", YamlValues.Of(Color.white));
            made.Add("m_Intensity", YamlNode.Scalar(1));
            made.Add("m_Range", YamlNode.Scalar(10));
            made.Add("m_SpotAngle", YamlNode.Scalar(30));
            made.Add("m_InnerSpotAngle", YamlNode.Scalar(21.80208f));
            made.Add("m_CookieSize", YamlNode.Scalar(10));
            made.Add("m_RenderMode", YamlNode.Scalar(0));
            var everything = YamlNode.Map();
            everything.Add("serializedVersion", YamlNode.Scalar(2));
            everything.Add("m_Bits", YamlNode.Scalar(uint.MaxValue));
            made.Add("m_CullingMask", everything);
            made.Add("m_RenderingLayerMask", YamlNode.Scalar(1));
            made.Add("m_Lightmapping", YamlNode.Scalar(4));
            made.Add("m_BounceIntensity", YamlNode.Scalar(1));
            made.Add("m_ColorTemperature", YamlNode.Scalar(6570));
            return made;
        }

        public LightType type
        {
            get => (LightType)Node.Int("m_Type");
            set => SetField("m_Type", YamlNode.Scalar((int)value));
        }
        public Color color
        {
            get => YamlValues.Color(Node.Find("m_Color"));
            set => SetField("m_Color", YamlValues.Of(value));
        }
        public float range
        {
            get => Node.Float("m_Range");
            set => SetField("m_Range", YamlNode.Scalar(value));
        }
        public float intensity
        {
            get => Node.Float("m_Intensity");
            set => SetField("m_Intensity", YamlNode.Scalar(value));
        }
        public LightRenderMode renderMode
        {
            get => (LightRenderMode)Node.Int("m_RenderMode");
            set => SetField("m_RenderMode", YamlNode.Scalar((int)value));
        }
        public LightShadows shadows
        {
            get => (LightShadows)(Node.FindPath("m_Shadows.m_Type")?.AsLong() ?? 0);
            set
            {
                Node.MapAt("m_Shadows").Set("m_Type", YamlNode.Scalar((int)value));
                MarkDirty();
            }
        }
    }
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
    public enum AudioClipLoadType { DecompressOnLoad, CompressedInMemory, Streaming }

    public class AudioClip : Object
    {
        /// <summary>Always, as bundles are built with it.</summary>
        public bool loadInBackground => true;
        public AudioClipLoadType loadType => AudioClipLoadType.CompressedInMemory;
    }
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

    public enum AnimatorUpdateMode { Normal, AnimatePhysics, UnscaledTime }
    public enum AnimatorCullingMode { AlwaysAnimate, CullUpdateTransforms, CullCompletely }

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

        public bool applyRootMotion
        {
            get => Node.Bool("m_ApplyRootMotion");
            set => SetField("m_ApplyRootMotion", YamlNode.Scalar(value));
        }
        public AnimatorUpdateMode updateMode
        {
            get => (AnimatorUpdateMode)Node.Int("m_UpdateMode");
            set => SetField("m_UpdateMode", YamlNode.Scalar((int)value));
        }
        public AnimatorCullingMode cullingMode
        {
            get => (AnimatorCullingMode)Node.Int("m_CullingMode");
            set => SetField("m_CullingMode", YamlNode.Scalar((int)value));
        }
        public bool hasTransformHierarchy => Node.Int("m_HasTransformHierarchy", 1) != 0;
        public AnimatorControllerParameter[] parameters =>
            (runtimeAnimatorController as UnityEditor.Animations.AnimatorController)?.parameters ?? [];
        /// <summary>No clip plays here.</summary>
        public bool IsParameterControlledByCurve(string name) => false;
        public bool IsParameterControlledByCurve(int id) => false;

        public bool isHuman => avatar?.isHuman == true;
        public Transform? GetBoneTransform(HumanBodyBones bone) =>
            avatar?.BoneOf(bone) is { } wanted
                ? GetComponentsInChildren<Transform>(true).FirstOrDefault(t => t.name == wanted)
                : null;
    }

    public class StateMachineBehaviour : ScriptableObject { }
}
