// Dev-only: writes what Unity feeds its shader compiler for REF_SHADER on d3d11 / Win64, so our
// own compile path can be checked against it: the preprocessed source of each pass/stage/variant
// and the platform defines. Run via run-ref.ps1 -Method RefShaderDump.Dump.
using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

public static class RefShaderDump
{
    // Writes Unity's generated code for every surface shader in Assets/RefShaders to
    // REF_OUT/surface/<file name>.generated.shader. Run via run-ref.ps1 -Method
    // RefShaderDump.DumpAllSurface.
    public static void DumpAllSurface()
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        if (string.IsNullOrEmpty(outDir)) throw new Exception("REF_OUT not set");
        var dir = Path.Combine(outDir, "surface");
        Directory.CreateDirectory(dir);
        if (EditorUserBuildSettings.activeBuildTarget != BuildTarget.StandaloneWindows64)
            EditorUserBuildSettings.SwitchActiveBuildTarget(BuildTargetGroup.Standalone, BuildTarget.StandaloneWindows64);
        PlayerSettings.colorSpace = ColorSpace.Linear;
        foreach (var path in Directory.GetFiles("Assets/RefShaders", "*.shader"))
        {
            if (!File.ReadAllText(path).Contains("#pragma surface")) continue;
            var shader = AssetDatabase.LoadAssetAtPath<Shader>(path.Replace('\\', '/'));
            if (shader == null) throw new Exception("not a shader: " + path);
            RefCube.DumpSurfaceCode(shader, Path.Combine(dir, Path.GetFileNameWithoutExtension(path) + ".generated.shader"));
        }
        Debug.Log("RefShaderDump: wrote " + dir);
    }

    public static void Dump()
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        var shaderName = Environment.GetEnvironmentVariable("REF_SHADER");
        if (string.IsNullOrEmpty(outDir) || string.IsNullOrEmpty(shaderName)) throw new Exception("REF_OUT/REF_SHADER not set");
        var dir = Path.Combine(outDir, "shaderdump-" + shaderName.Replace('/', '_'));
        Directory.CreateDirectory(dir);
        if (EditorUserBuildSettings.activeBuildTarget != BuildTarget.StandaloneWindows64)
            EditorUserBuildSettings.SwitchActiveBuildTarget(BuildTargetGroup.Standalone, BuildTarget.StandaloneWindows64);
        // VRChat projects use linear color space; it changes the shader defines.
        PlayerSettings.colorSpace = ColorSpace.Linear;

        var shader = Shader.Find(shaderName);
        if (shader == null) throw new Exception("shader not found: " + shaderName);

        var info = new StringBuilder();
        foreach (GraphicsTier tier in Enum.GetValues(typeof(GraphicsTier)))
        {
            var defs = ShaderUtil.GetShaderPlatformKeywordsForBuildTarget(ShaderCompilerPlatform.D3D, BuildTarget.StandaloneWindows64, tier);
            info.AppendLine("tier " + tier + ": " + string.Join(" ", defs.Select(d => d.ToString())));
        }
        info.AppendLine("colorSpace " + PlayerSettings.colorSpace);

        var methods = typeof(ShaderUtil).GetMethods(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static)
            .Where(m => m.Name == "PreprocessShaderVariant").ToArray();
        foreach (var m in methods)
            info.AppendLine("method " + m + " (" + string.Join(", ", m.GetParameters().Select(p => p.ParameterType.Name + " " + p.Name)) + ")");
        var pre = methods.FirstOrDefault(m => !m.Name.EndsWith("_Injected") && m.GetParameters().Length >= 8);
        if (pre == null) throw new Exception("PreprocessShaderVariant not found");

        var data = ShaderUtil.GetShaderData(shader);
        string[][] variants = { new string[0], new[] { "STEREO_INSTANCING_ON" }, new[] { "UNITY_SINGLE_PASS_STEREO" } };
        // REF_DUMP_VARIANTS (optional): ';'-separated variants, each a space-separated keyword
        // list ("-" = none), instead of the stereo ones. REF_DUMP_PASS (optional): pass index.
        var variantsEnv = Environment.GetEnvironmentVariable("REF_DUMP_VARIANTS");
        if (!string.IsNullOrEmpty(variantsEnv))
            variants = variantsEnv.Split(';').Select(v => v.Trim() == "-" ? new string[0]
                : v.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries)).ToArray();
        var passEnv = Environment.GetEnvironmentVariable("REF_DUMP_PASS");
        int onlyPass = string.IsNullOrEmpty(passEnv) ? -1 : int.Parse(passEnv);
        for (int si = 0; si < data.SubshaderCount; si++)
        {
            var sub = data.GetSubshader(si);
            for (int pi = 0; pi < sub.PassCount; pi++)
            {
                if (onlyPass >= 0 && pi != onlyPass) continue;
                foreach (var stage in new[] { ShaderType.Vertex, ShaderType.Fragment })
                {
                    foreach (var kw in variants)
                    {
                        var args = pre.GetParameters().Select(p =>
                        {
                            switch (p.Name)
                            {
                                case "shader": return (object)shader;
                                case "subShaderIndex": return si;
                                case "passId": return pi;
                                case "shaderType": return stage;
                                case "keywords": return kw;
                                case "shaderCompilerPlatform": return ShaderCompilerPlatform.D3D;
                                case "buildTarget": return BuildTarget.StandaloneWindows64;
                                case "tier": return GraphicsTier.Tier1;
                                case "platformKeywords":
                                    return ShaderUtil.GetShaderPlatformKeywordsForBuildTarget(ShaderCompilerPlatform.D3D, BuildTarget.StandaloneWindows64, GraphicsTier.Tier1);
                                case "stripLineDirectives": return false;
                                default: throw new Exception("unknown parameter " + p.Name);
                            }
                        }).ToArray();
                        var result = pre.Invoke(null, args);
                        var t = result.GetType();
                        var code = (string)t.GetProperty("PreprocessedCode").GetValue(result);
                        var ok = t.GetProperty("Success").GetValue(result);
                        var name = string.Format("s{0}p{1}-{2}-{3}.hlsl", si, pi, stage, kw.Length == 0 ? "none" : string.Join("+", kw));
                        File.WriteAllText(Path.Combine(dir, name), code ?? "");
                        info.AppendLine(name + " success=" + ok);
                    }
                }
            }
        }
        File.WriteAllText(Path.Combine(dir, "info.txt"), info.ToString());
        Debug.Log("RefShaderDump: wrote " + dir);
    }
}
