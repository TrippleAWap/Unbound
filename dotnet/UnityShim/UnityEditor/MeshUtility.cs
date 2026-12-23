using UnityEngine;
using UnityShim.Yaml;

namespace UnityEditor;

public enum ModelImporterMeshCompression { Off, Low, Medium, High }

public static class MeshUtility
{
    private const string Compression = "m_MeshCompression";

    public static ModelImporterMeshCompression GetMeshCompression(Mesh mesh) =>
        (ModelImporterMeshCompression)mesh.Node.Int(Compression);
    public static void SetMeshCompression(Mesh mesh, ModelImporterMeshCompression compression) =>
        mesh.SetField(Compression, YamlNode.Scalar((int)compression));
    public static void Optimize(Mesh mesh) { }
}
