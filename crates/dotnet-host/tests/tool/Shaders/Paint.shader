Shader "Test/Paint"
{
    Properties { _Color ("Color", Color) = (1, 1, 1, 1) }
    SubShader { Pass {
        HLSLPROGRAM
        #include "Paint.hlsl"
        ENDHLSL
    } }
}
