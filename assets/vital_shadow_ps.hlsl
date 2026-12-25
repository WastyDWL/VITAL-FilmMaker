sampler2D base_map:register(s0);
float4 settings:register(c0);
float4 main(float2 uv:TEXCOORD0,float depth:TEXCOORD1):COLOR0{
    if(settings.x>0.5)clip(tex2D(base_map,uv).a-0.5);
    // Encode depth as 16 bits in the standard D3D9 A8R8G8B8 target (no optional float RT required).
    float q=floor(saturate(depth)*65535+0.5);
    float hi=floor(q/256);
    return float4(hi/255,(q-hi*256)/255,0,1);
}
