using System.Runtime.CompilerServices;
using UnityEditor;
using UnityEditor.Animations;
using UnityEngine;
using UnityEngine.Animations;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>Unity's own classes by the numbers its files give them.</summary>
internal static class ObjectTypes
{
    public const int Transform = 4;
    public const int Mesh = 43;
    public const int Script = 114;

    private static readonly (int Id, string Name, Type Type)[] All =
    [
        (1, "GameObject", typeof(GameObject)),
        (4, "Transform", typeof(Transform)),
        (20, "Camera", typeof(Camera)),
        (21, "Material", typeof(Material)),
        (23, "MeshRenderer", typeof(MeshRenderer)),
        (28, "Texture2D", typeof(Texture2D)),
        (33, "MeshFilter", typeof(MeshFilter)),
        (Mesh, "Mesh", typeof(UnityEngine.Mesh)),
        (48, "Shader", typeof(Shader)),
        (49, "TextAsset", typeof(TextAsset)),
        (41, "OcclusionPortal", typeof(OcclusionPortal)),
        (50, "Rigidbody2D", typeof(Rigidbody2D)),
        (54, "Rigidbody", typeof(Rigidbody)),
        (64, "MeshCollider", typeof(MeshCollider)),
        (65, "BoxCollider", typeof(BoxCollider)),
        (74, "AnimationClip", typeof(AnimationClip)),
        (82, "AudioSource", typeof(AudioSource)),
        (83, "AudioClip", typeof(AudioClip)),
        (89, "Cubemap", typeof(Cubemap)),
        (90, "Avatar", typeof(Avatar)),
        (91, "AnimatorController", typeof(AnimatorController)),
        (95, "Animator", typeof(Animator)),
        (96, "TrailRenderer", typeof(TrailRenderer)),
        (81, "AudioListener", typeof(AudioListener)),
        (111, "Animation", typeof(Animation)),
        (108, "Light", typeof(Light)),
        (Script, "MonoBehaviour", typeof(MonoBehaviour)),
        (115, "MonoScript", typeof(MonoScript)),
        (120, "LineRenderer", typeof(LineRenderer)),
        (123, "LensFlare", typeof(LensFlare)),
        (124, "FlareLayer", typeof(FlareLayer)),
        (59, "HingeJoint", typeof(HingeJoint)),
        (138, "FixedJoint", typeof(FixedJoint)),
        (144, "CharacterJoint", typeof(CharacterJoint)),
        (145, "SpringJoint", typeof(SpringJoint)),
        (146, "WheelCollider", typeof(WheelCollider)),
        (153, "ConfigurableJoint", typeof(ConfigurableJoint)),
        (154, "TerrainCollider", typeof(TerrainCollider)),
        (135, "SphereCollider", typeof(SphereCollider)),
        (136, "CapsuleCollider", typeof(CapsuleCollider)),
        (137, "SkinnedMeshRenderer", typeof(SkinnedMeshRenderer)),
        (102, "TextMesh", typeof(TextMesh)),
        (182, "WindZone", typeof(WindZone)),
        (183, "Cloth", typeof(Cloth)),
        (192, "OcclusionArea", typeof(OcclusionArea)),
        (193, "Tree", typeof(Tree)),
        (205, "LODGroup", typeof(LODGroup)),
        (222, "CanvasRenderer", typeof(CanvasRenderer)),
        (187, "Texture2DArray", typeof(Texture2DArray)),
        (198, "ParticleSystem", typeof(ParticleSystem)),
        (199, "ParticleSystemRenderer", typeof(ParticleSystemRenderer)),
        (206, "BlendTree", typeof(BlendTree)),
        (212, "SpriteRenderer", typeof(SpriteRenderer)),
        (221, "AnimatorOverrideController", typeof(AnimatorOverrideController)),
        (224, "RectTransform", typeof(RectTransform)),
        (319, "AvatarMask", typeof(AvatarMask)),
        (320, "PlayableDirector", typeof(Behaviour)),
        (1101, "AnimatorStateTransition", typeof(AnimatorStateTransition)),
        (1102, "AnimatorState", typeof(AnimatorState)),
        (1107, "AnimatorStateMachine", typeof(AnimatorStateMachine)),
        (1109, "AnimatorTransition", typeof(AnimatorTransition)),
        (1183024399, "LookAtConstraint", typeof(LookAtConstraint)),
        (1773428102, "ParentConstraint", typeof(ParentConstraint)),
        (1818360608, "PositionConstraint", typeof(PositionConstraint)),
        (1818360609, "RotationConstraint", typeof(RotationConstraint)),
        (1818360610, "ScaleConstraint", typeof(ScaleConstraint)),
        (895512359, "AimConstraint", typeof(AimConstraint)),
    ];

    private static readonly Dictionary<int, (string Name, Type Type)> ById =
        All.ToDictionary(t => t.Id, t => (t.Name, t.Type));
    private static readonly Dictionary<Type, int> Ids =
        All.Where(t => t.Name == t.Type.Name).ToDictionary(t => t.Type, t => t.Id);
    /// <summary>Names of classes met in files that there is no type for.</summary>
    private static readonly Dictionary<int, string> OtherNames = [];

    public static string NameOf(int id) =>
        ById.TryGetValue(id, out var known) ? known.Name : OtherNames.GetValueOrDefault(id, "Object");

    public static Type TypeOf(int id) => ById.TryGetValue(id, out var known) ? known.Type : typeof(Object);

    public static int IdOf(Type type)
    {
        for (var t = type; t is not null; t = t.BaseType)
            if (Ids.TryGetValue(t, out var id))
                return id;
        return typeof(ScriptableObject).IsAssignableFrom(type) ? Script : 0;
    }

    /// <summary>Makes a document's object. <paramref name="announce"/> is told before its fields are
    /// read, as those may lead back to it.</summary>
    public static Object Load(YamlDocument document, AssetFile file, Action<Object> announce)
    {
        var type = TypeOf(document);
        var made = typeof(IScript).IsAssignableFrom(type)
            ? Scripts.Construct(type)
            : (Object)RuntimeHelpers.GetUninitializedObject(type);
        made.Bind(document.ClassId, document.Body, file, document.FileId);
        announce(made);
        if (made is IScript script)
            script.ReadFields();
        return made;
    }

    private static Type TypeOf(YamlDocument document)
    {
        if (document.ClassId == Script)
            return Scripts.TypeOfObject(document.Body);
        if (ById.TryGetValue(document.ClassId, out var known))
            return known.Type;
        OtherNames[document.ClassId] = document.TypeName;
        return document.Body.Find("m_GameObject") is null ? typeof(Object) : typeof(Component);
    }
}
