// Dev-only reference shader: one pass per instruction class (uint/int math, texture
// sample/load/compare/bias/grad, conversions and movc, dynamic branches), so the
// ALU/texture/flow/temp statistics Unity stores per program can be tied to FXC's STAT counts
// (see tools/unity-ref/README.md). Every pass draws nothing useful.
Shader "Ref/Stats"
{
    Properties
    {
        _MainTex ("Texture", 2D) = "white" {}
        _Bits ("Bits", Int) = 5
    }
    CGINCLUDE
    #include "UnityCG.cginc"

    struct v2f
    {
        float4 pos : SV_POSITION;
        float2 uv : TEXCOORD0;
    };

    v2f vert(float4 vertex : POSITION, float2 uv : TEXCOORD0)
    {
        v2f o;
        o.pos = UnityObjectToClipPos(vertex);
        o.uv = uv;
        return o;
    }

    sampler2D _MainTex;
    Texture2D _LoadTex;
    Texture2D _ShadowTex;
    SamplerComparisonState sampler_ShadowTex;
    uint _Bits;
    int _Count;
    ENDCG

    SubShader
    {
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            float4 frag(v2f i) : SV_Target
            {
                uint u = asuint(i.uv.x);
                u = ((u ^ _Bits) >> 3) * 7u + (u % 5u);
                return float4(asfloat(u), 0, 0, 1);
            }
            ENDCG
        }
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            float4 frag(v2f i) : SV_Target
            {
                int k = (int)(i.uv.x * 10) * _Count - (_Count >> 1);
                return float4(k, k / 3, 0, 1);
            }
            ENDCG
        }
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            float4 frag(v2f i) : SV_Target
            {
                float4 c = tex2Dlod(_MainTex, float4(i.uv, 0, 2));
                c += tex2Dbias(_MainTex, float4(i.uv, 0, 1));
                c += tex2Dgrad(_MainTex, i.uv, ddx(i.uv), ddy(i.uv));
                c += _LoadTex.Load(int3(i.uv * 64, 0));
                c += _ShadowTex.SampleCmpLevelZero(sampler_ShadowTex, i.uv, 0.5);
                return c;
            }
            ENDCG
        }
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            float4 frag(v2f i) : SV_Target
            {
                float f = i.uv.x > 0.5 ? i.uv.y : i.uv.x;
                uint u = (uint)(f * 100);
                return float4(f, (float)u, (float)(int)i.uv.y, 1);
            }
            ENDCG
        }
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            float4 frag(v2f i) : SV_Target
            {
                float4 c = float4(i.uv, 0, 1);
                [branch] if (i.uv.x > 0.5)
                {
                    c = tex2D(_MainTex, i.uv);
                }
                [loop] for (int k = 0; k < _Count; k++)
                {
                    c.x += 0.1;
                }
                clip(c.y - 0.1);
                return c;
            }
            ENDCG
        }
    }
}
