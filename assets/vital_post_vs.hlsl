struct Out{float4 pos:POSITION0;float2 uv:TEXCOORD0;};Out main(float3 p:POSITION0,float2 uv:TEXCOORD0){Out o;o.pos=float4(p,1);o.uv=uv;return o;}
