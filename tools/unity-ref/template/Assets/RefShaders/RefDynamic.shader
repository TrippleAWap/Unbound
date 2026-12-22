// Dev-only reference shader: dynamic_branch keywords, global and _local, next to a multi_compile set.
Shader "Ref/Dynamic"
{
    Properties { _Color ("Color", Color) = (1, 1, 1, 1) }
    SubShader
    {
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile _ KW_A
            #pragma dynamic_branch _ FOG_LINEAR
            #pragma dynamic_branch _ FOG_EXP
            #pragma dynamic_branch_local LOC_X LOC_Y
            #include "UnityCG.cginc"
            float4 _Color;
            struct v2f { float4 pos : SV_POSITION; float4 c : TEXCOORD0; };
            v2f vert(float4 v : POSITION)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(v);
                o.c = 0;
                if (LOC_Y) o.c.x = 0.5;
                return o;
            }
            float4 frag(v2f i) : SV_Target
            {
                float4 c = _Color + i.c;
                #if defined(FOG_LINEAR) || defined(FOG_EXP)
                c.g *= 0.3;
                #endif
                if (FOG_LINEAR) c.r *= 0.5;
                if (FOG_EXP) c.b *= 0.5;
                #ifdef KW_A
                c.a = 0;
                #endif
                return c;
            }
            ENDCG
        }
    }
}
