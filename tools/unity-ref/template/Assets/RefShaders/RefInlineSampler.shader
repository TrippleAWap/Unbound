// Dev-only reference shader: inline sampler states (samplers named after a filter and wrap mode
// instead of a texture), as Poiyomi declares them. Shows how Unity stores them in the blob;
// _EXTRA adds a sampler only that variant uses.
Shader "Ref/InlineSampler"
{
    Properties
    {
        _MainTex ("Main", 2D) = "white" {}
        _Second ("Second", 2D) = "white" {}
        _Third ("Third", 2D) = "white" {}
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 5.0
            #pragma multi_compile _ _EXTRA
            #include "UnityCG.cginc"

            Texture2D _MainTex;
            SamplerState sampler_MainTex;
            Texture2D _Second;
            Texture2D _Third;
            SamplerState sampler_point_clamp;
            SamplerState sampler_linear_repeat;
            SamplerState sampler_trilinear_clamp;
            SamplerState sampler_point_repeat;
            SamplerState sampler_linear_clampU_mirrorV;
            SamplerState sampler_trilinear_mirroronce_aniso8;
            SamplerState sampler_LTCGI_trilinear_clamp_sampler;
            SamplerComparisonState sampler_linear_clamp_compare;

            struct v2f { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };

            v2f vert(float4 vertex : POSITION, float2 uv : TEXCOORD0)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(vertex);
                o.uv = uv;
                return o;
            }

            float4 frag(v2f i) : SV_Target
            {
                float4 c = _MainTex.Sample(sampler_MainTex, i.uv);
                c += _Second.Sample(sampler_point_clamp, i.uv);
                c += _Third.Sample(sampler_linear_repeat, i.uv * 2);
                c += _Second.Sample(sampler_trilinear_clamp, i.uv * 3);
                #ifdef _EXTRA
                c += _MainTex.Sample(sampler_point_repeat, i.uv * 4);
                #endif
                c += _Third.Sample(sampler_linear_clampU_mirrorV, i.uv * 5);
                c += _Second.Sample(sampler_trilinear_mirroronce_aniso8, i.uv * 6);
                c += _Third.Sample(sampler_LTCGI_trilinear_clamp_sampler, i.uv * 7);
                c += _MainTex.SampleCmp(sampler_linear_clamp_compare, i.uv, 0.5);
                return c;
            }
            ENDCG
        }
    }
}
