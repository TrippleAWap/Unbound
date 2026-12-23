using UnityEngine;

// The few parts of the VRChat SDK that shader tools use, for when the user has no SDK installed.
namespace VRC.SDKBase.Editor.BuildPipeline
{
    public enum VRCSDKRequestedBuildType { Avatar, Scene }

    public interface IVRCSDKOrderedCallback
    {
        int callbackOrder { get; }
    }

    public interface IVRCSDKPreprocessAvatarCallback : IVRCSDKOrderedCallback
    {
        bool OnPreprocessAvatar(GameObject avatarGameObject);
    }

    public interface IVRCSDKPostprocessAvatarCallback : IVRCSDKOrderedCallback
    {
        void OnPostprocessAvatar();
    }

    public interface IVRCSDKBuildRequestedCallback : IVRCSDKOrderedCallback
    {
        bool OnBuildRequested(VRCSDKRequestedBuildType requestedBuildType);
    }
}

namespace VRC.SDKBase
{
    public interface IEditorOnly { }

    public class VRC_AvatarDescriptor : MonoBehaviour { }

    public class VRC_SceneDescriptor : MonoBehaviour { }
}

namespace VRC.SDK3.Avatars.Components
{
    public class VRCAvatarDescriptor : VRC.SDKBase.VRC_AvatarDescriptor
    {
        public enum AnimLayerType { Base, Additive = 2, Gesture, Action, FX, Sitting, TPose, IKPose }

        [Serializable]
        public struct CustomAnimLayer
        {
            public bool isEnabled;
            public AnimLayerType type;
            public RuntimeAnimatorController? animatorController;
            public AvatarMask? mask;
            public bool isDefault;
        }

        public bool customizeAnimationLayers;
        public CustomAnimLayer[] baseAnimationLayers = [];
        public CustomAnimLayer[] specialAnimationLayers = [];
    }
}
