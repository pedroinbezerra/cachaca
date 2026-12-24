#version 450
layout(set=0,binding=0) uniform sampler2D t;
layout(push_constant) uniform P{ uint voltas; } p;
layout(location=0) out vec4 cor;
void main(){
  vec2 uv=gl_FragCoord.xy/512.0; vec4 a=vec4(0);
  for(uint i=0;i<p.voltas;i++){ vec4 s=texture(t,uv); a+=s; uv=uv*1.01+s.xy*0.01+vec2(0.013,0.007); a=fract(a*1.37+sin(a.yzwx)); }
  cor=a;
}
