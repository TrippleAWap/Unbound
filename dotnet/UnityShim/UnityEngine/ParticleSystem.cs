using UnityShim.Yaml;

namespace UnityEngine;

public enum ParticleSystemSimulationSpace { Local, World, Custom }
public enum ParticleSystemCollisionType { Planes, World }
public enum ParticleSystemRenderMode { Billboard, Stretch, HorizontalBillboard, VerticalBillboard, Mesh, None }
public enum ParticleSystemShapeType
{
    Sphere, SphereShell, Hemisphere, HemisphereShell, Cone, Box, Mesh, ConeShell, ConeVolume, ConeVolumeShell, Circle,
    CircleEdge, SingleSidedEdge, MeshRenderer, SkinnedMeshRenderer, BoxShell, BoxEdge, Donut, Rectangle, Sprite,
    SpriteRenderer,
}

/// <summary>Modules read and write the particle system they come from.</summary>
public enum ParticleSystemStopAction { None, Disable, Destroy, Callback }

public class ParticleSystem : Component
{
    public MainModule main => new(this);
    public ShapeModule shape => new(this);
    public CollisionModule collision => new(this);
    public TriggerModule trigger => new(this);
    public SubEmittersModule subEmitters => new(this);
    public LightsModule lights => new(this);
    public TrailModule trails => new(this);
    public EmissionModule emission => new(this);

    private T? Reference<T>(string path) where T : Object => Resolve<T>(Node.FindPath(path));
    private bool IsOn(string module) => Node.Find(module)?.Bool("enabled") == true;
    private void Set(string module, string field, YamlNode value)
    {
        Node.MapAt(module).Set(field, value);
        MarkDirty();
    }

    private Component? ItemOf(string path, int index, string? field = null)
    {
        var item = Node.FindPath(path)?.Items[index];
        return Resolve<Component>(field is null ? item : item?.Find(field));
    }
    private int CountOf(string path) => Node.FindPath(path) is { Kind: YamlKind.Sequence } list ? list.Items.Count : 0;

    public readonly struct MainModule(ParticleSystem system)
    {
        public ParticleSystemSimulationSpace simulationSpace
        {
            get => (ParticleSystemSimulationSpace)system.Node.Int("moveWithTransform");
            set => system.SetField("moveWithTransform", YamlNode.Scalar((int)value));
        }
        public Transform? customSimulationSpace
        {
            get => system.GetReference<Transform>("moveWithCustomTransform");
            set => system.SetReference("moveWithCustomTransform", value);
        }
        public int maxParticles
        {
            get => system.Node.FindPath("InitialModule.maxNumParticles") is { } saved ? (int)saved.AsLong() : 0;
            set => system.Set("InitialModule", "maxNumParticles", YamlNode.Scalar(value));
        }
        public ParticleSystemStopAction stopAction
        {
            get => (ParticleSystemStopAction)system.Node.Int("stopAction");
            set => system.SetField("stopAction", YamlNode.Scalar((int)value));
        }
        public bool loop => system.Node.Bool("looping");
        public bool playOnAwake => system.Node.Bool("playOnAwake");
    }

    public readonly struct ShapeModule(ParticleSystem system)
    {
        public bool enabled
        {
            get => system.IsOn("ShapeModule");
            set => system.Set("ShapeModule", "enabled", YamlNode.Scalar(value));
        }
        public ParticleSystemShapeType shapeType => (ParticleSystemShapeType)(system.Node.Find("ShapeModule")?.Int("type") ?? 0);
        public Mesh? mesh
        {
            get => system.Reference<Mesh>("ShapeModule.m_Mesh");
            set => system.Set("ShapeModule", "m_Mesh", YamlNode.Reference(value));
        }
        public MeshRenderer? meshRenderer
        {
            get => system.Reference<MeshRenderer>("ShapeModule.m_MeshRenderer");
            set => system.Set("ShapeModule", "m_MeshRenderer", YamlNode.Reference(value));
        }
        public SkinnedMeshRenderer? skinnedMeshRenderer
        {
            get => system.Reference<SkinnedMeshRenderer>("ShapeModule.m_SkinnedMeshRenderer");
            set => system.Set("ShapeModule", "m_SkinnedMeshRenderer", YamlNode.Reference(value));
        }
        public SpriteRenderer? spriteRenderer => system.Reference<SpriteRenderer>("ShapeModule.m_SpriteRenderer");
    }

    public readonly struct CollisionModule(ParticleSystem system)
    {
        public bool enabled => system.IsOn("CollisionModule");
        public ParticleSystemCollisionType type => (ParticleSystemCollisionType)(system.Node.Find("CollisionModule")?.Int("type") ?? 0);
        public int planeCount => system.CountOf("CollisionModule.m_Planes");
        public Transform? GetPlane(int index) => system.ItemOf("CollisionModule.m_Planes", index) as Transform;
    }

    public readonly struct TriggerModule(ParticleSystem system)
    {
        public bool enabled => system.IsOn("TriggerModule");
        public int colliderCount => system.CountOf("TriggerModule.primitives");
        public Component? GetCollider(int index) => system.ItemOf("TriggerModule.primitives", index);
    }

    public readonly struct SubEmittersModule(ParticleSystem system)
    {
        public bool enabled => system.IsOn("SubModule");
        public int subEmittersCount => system.CountOf("SubModule.subEmitters");
        public ParticleSystem? GetSubEmitterSystem(int index) =>
            system.ItemOf("SubModule.subEmitters", index, "emitter") as ParticleSystem;
    }

    public readonly struct LightsModule(ParticleSystem system)
    {
        public bool enabled => system.IsOn("LightsModule");
        public Light? light => system.Reference<Light>("LightsModule.light");
    }

    public readonly struct TrailModule(ParticleSystem system)
    {
        public bool enabled => system.IsOn("TrailModule");
    }

    public readonly struct EmissionModule(ParticleSystem system)
    {
        public bool enabled
        {
            get => system.IsOn("EmissionModule");
            set => system.Set("EmissionModule", "enabled", YamlNode.Scalar(value));
        }
    }
}
