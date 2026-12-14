// Dev-only reference surface shader: worldPos and viewDir Input members (differs from RefSurface.shader only there), for
// Unity's generated code and built Shader object (RefCube.BuildAll).
Shader "Ref/RefSurfaceWorldPos"
{
    Properties
    {
        _Color ("Color", Color) = (1, 1, 1, 1)
        _MainTex ("Albedo", 2D) = "white" {}

    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        LOD 200

        CGPROGRAM
        #pragma surface surf Standard fullforwardshadows
        #pragma target 3.0

        sampler2D _MainTex;
        fixed4 _Color;

        struct Input
        {
            float2 uv_MainTex;
            float3 worldPos;
            float3 viewDir;
        };

        void surf(Input IN, inout SurfaceOutputStandard o)
        {
            fixed4 c = tex2D(_MainTex, IN.uv_MainTex) * _Color;
            o.Albedo = c.rgb;
            o.Emission = frac(IN.worldPos) * saturate(dot(normalize(IN.viewDir), float3(0, 0, 1)));
            o.Alpha = c.a;
        }
        ENDCG
    }
}
