// Explicit native vertex streams; ps_3_0 requires a matching programmable vertex stage.
row_major float4x4 world_mat : register(c0);
row_major float4x4 view_mat : register(c4);
row_major float4x4 proj_mat : register(c8);
float4 ambient : register(c12); // w: enable original model light grid
float4 direct_light : register(c13);
float4 light_direction : register(c14);
float4 wind : register(c15); // w: SUNFLOWER
struct Out {
 float4 position:POSITION0;
 float4 diffuse:COLOR0;
 float2 uv:TEXCOORD0;
 float2 lm:TEXCOORD1;
 float2 maskuv:TEXCOORD2;
 float4 envuv:TEXCOORD3;
 float2 height_depth:TEXCOORD4;
 float4 projected:TEXCOORD5;
 float3 worldpos:TEXCOORD6;
 float3 worldnormal:TEXCOORD7;
};
Out main(float3 position:POSITION0,float3 normal:NORMAL0,float4 diffuse:COLOR0,float2 uv:TEXCOORD0,float2 lm:TEXCOORD1,float2 maskuv:TEXCOORD2){
 Out o;
 float4 wp=mul(float4(position,1),world_mat);
 if(wind.z>0.5) wp.x+=sin(wp.x*2+wind.x)*wind.y*maskuv.x;
 float4 vp=mul(wp,view_mat);
 o.position=mul(vp,proj_mat);
 float3 wn=normalize(mul(float4(normal,0),world_mat).xyz);
 float3 vn=normalize(mul(float4(wn,0),view_mat).xyz);
 float3 rv=reflect(normalize(vp.xyz),vn);
 float f=sqrt(saturate(0.5-0.5*rv.z));
 // VSF 211: the fake-water reflection texture is a directional map, never a tiled surface.
 float3 rw=mul((float3x3)view_mat,rv);
 o.envuv.xy=(rv.xy*f*0.25+0.5)*float2(1,-1);
 o.envuv.zw=rw.xz*0.45+0.5;
 float ndl=light_direction.w>0.5?1:saturate(dot(wn,-light_direction.xyz));
 o.diffuse=float4(ambient.w>0.5?saturate(ambient.xyz+direct_light.xyz*ndl):diffuse.rgb,diffuse.a);
 o.uv=uv;o.lm=lm;o.maskuv=maskuv;o.height_depth=float2(wp.y,vp.z);
 o.projected=float4(o.position.xy,o.position.w,saturate(abs(dot(vn,normalize(vp.xyz)))));
 o.worldpos=wp.xyz;o.worldnormal=wn;
 return o;
}
