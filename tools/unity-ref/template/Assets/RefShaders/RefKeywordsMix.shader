// Dev-only reference shader: how built-in shorthand sets interleave with user keyword sets,
// how stage-specific sets are ordered in m_KeywordNames, and shader_feature defaults when the
// first keyword is not "_". Build with -Keywords '_FX P_SF SFB' (see tools/unity-ref/README.md).
Shader "Ref/KeywordsMix"
{
    Properties
    {
        _Color ("Color", Color) = (1, 1, 1, 1)
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        Pass
        {
            Tags { "LightMode"="ForwardBase" }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile _ KW_X
            #pragma multi_compile_fwdbase
            #pragma shader_feature_local _FX
            #pragma multi_compile_fog
            #pragma multi_compile_fragment _ FRAG_M
            #pragma multi_compile_instancing
            #include "UnityCG.cginc"
            #include "AutoLight.cginc"
            float4 _Color;
            struct v2f { float4 pos : SV_POSITION; SHADOW_COORDS(0) UNITY_FOG_COORDS(1) };
            v2f vert(appdata_base v)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(v.vertex);
                #ifdef KW_X
                o.pos.x += 0.1;
                #endif
                TRANSFER_SHADOW(o);
                UNITY_TRANSFER_FOG(o, o.pos);
                return o;
            }
            float4 frag(v2f i) : SV_Target
            {
                float4 c = _Color * SHADOW_ATTENUATION(i);
                #ifdef _FX
                c.r *= 0.5;
                #endif
                #ifdef FRAG_M
                c.g *= 0.5;
                #endif
                UNITY_APPLY_FOG(i.fogCoord, c);
                return c;
            }
            ENDCG
        }
        Pass
        {
            Name "Order"
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile _ P_A
            #pragma shader_feature_fragment _ P_SF
            #pragma multi_compile_fragment _ P_FR
            #pragma multi_compile_vertex _ P_VX
            #pragma multi_compile MA MB
            #pragma shader_feature SFA SFB
            #pragma shader_feature SFC SFD
            #include "UnityCG.cginc"
            float4 _Color;
            float4 vert(float4 v : POSITION) : SV_POSITION
            {
                float4 p = UnityObjectToClipPos(v);
                #ifdef P_VX
                p.x += 0.1;
                #endif
                #ifdef MB
                p.y += 0.1;
                #endif
                return p;
            }
            float4 frag() : SV_Target
            {
                float4 c = _Color;
                #ifdef P_A
                c.r *= 0.5;
                #endif
                #ifdef P_SF
                c.g *= 0.5;
                #endif
                #ifdef P_FR
                c.b *= 0.5;
                #endif
                #ifdef SFB
                c.a *= 0.5;
                #endif
                #ifdef SFD
                c.a *= 0.25;
                #endif
                return c;
            }
            ENDCG
        }
    }
}
