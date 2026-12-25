// BLOOM1/BLOOM2/BLOOM3 equations identified in native DX8RENDER PSH313/315/316.
// This implementation uses a reduced-resolution ping-pong target; native composite strength is not yet resolved.
sampler2D scene_tex:register(s0);
float4 settings:register(c0); // direction/texel size, mix strength, unused
#ifndef BLOOM_PASS
#define BLOOM_PASS 0
#endif
float4 main(float2 uv:TEXCOORD0):COLOR0{
#if BLOOM_PASS == 0
    return float4(saturate((tex2D(scene_tex,uv).rgb-0.125)*4),1);
#elif BLOOM_PASS == 1
    float2 d=settings.xy;
    return (tex2D(scene_tex,uv-d*1.5)+tex2D(scene_tex,uv-d*0.5)+tex2D(scene_tex,uv+d*0.5)+tex2D(scene_tex,uv+d*1.5))*0.25;
#else
    return float4(tex2D(scene_tex,uv).rgb*settings.z,1);
#endif
}
