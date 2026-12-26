#include <metal_stdlib>
#pragma clang fp contract(off)
using namespace metal;

// Packed triplets match the original image and guide. Coordinates include
// the immutable strip halo, except for writes which start at row zero.
struct Params {
    int w, h, first, rows;
    int stride;
    float gain, sigma, sharp, scale, grain, fine, wavelet;
    uint version;
    float profile[7];
    float v27_profile[7];
};
typedef const device packed_float3* Guide;
inline float sq(float a) { return a * a; }
// Correct the rounding error of the hardware reciprocal using the residual.
// Filter denominators are positive. Keep all non-FMA sums in CPU order.
inline float quotient(float a, float b) {
    float q = a / b;
    return fma(fma(-q, b, a), 1.0f / b, q);
}
inline float3 rgb(float3 c) {
    return float3(c.x + 1.402f*c.z, c.x - 0.344136f*c.y - 0.714136f*c.z, c.x + 1.772f*c.y);
}
inline float3 repair(float3 p, Guide g, int i, int w, float amount) {
    float excess = min(p.r,p.b) - p.g;
    float y = g[i].x;
    if (excess <= 0.012f || y <= 0.015f) return p;
    float support = 0, total = 0;
    float2 tint = 0;
    int steps[] = {1,w-1,w,w+1};
    for(int k=0;k<4;k++) for(int sign=1; sign>=-1; sign-=2) {
        int d = sign*steps[k], j = i+3*d;
        if (g[i+2*d].x > g[j].x) j=i+2*d;
        if (g[i+d].x > g[j].x) j=i+d;
        if (g[j].x < 0.42f || g[j].x < y*1.6f) continue;
        float3 a = rgb(g[j]);
        float white = min(min(a.x,a.y),a.z);
        if (white < 0.32f || white < 0.68f*max(max(a.x,a.y),a.z)) continue;
        float3 farPixel = g[i-3*d];
        float3 b = rgb(farPixel);
        if (farPixel.x<=0 || farPixel.x>y*1.5f || min(b.r,b.b)-b.g>0.08f*farPixel.x) continue;
        float weight=min((white-0.32f)*3,1.0f);
        support=max(support,weight);
        tint += quotient(weight,farPixel.x+0.012f)*farPixel.yz;
        total += weight;
    }
    if(total>0) {
        tint = y*clamp(float2(quotient(tint.x,total),quotient(tint.y,total)),-0.14f,0.14f);
        float k=amount*support*min(1.0f,quotient(excess-0.012f,0.12f*y+0.008f));
        p += k*(rgb(float3(y,tint))-p);
    }
    return p;
}

kernel void chroma_pass(Guide g [[buffer(0)]], device packed_float3* out [[buffer(1)]],
                        constant Params &p [[buffer(2)]], uint2 pos [[thread_position_in_grid]]) {
    int x=pos.x, y=pos.y+p.first, w=p.w;
    if(x>=w || int(pos.y)>=p.rows) return;
    int i=y*w+x, dst=int(pos.y)*w+x;
    float3 c=g[i], pixel=out[dst];
    if(p.gain>0) {
        float inv=quotient(1.0f,p.sigma*p.sigma*(0.15f+4*clamp(c.x,0.0f,1.0f)));
        float2 sum=0;
        float total=1;
        int taps[]={-3,-1,0,1,3};
        for(int a=0;a<5;a++) {
            int dy=taps[a], yy=y+dy*p.stride;
            if(yy<0 || yy>=p.h) continue;
            for(int b=0;b<5;b++) {
                int dx=taps[b], xx=x+dx*p.stride;
                if(xx<0 || xx>=w || (dx==0 && dy==0)) continue;
                float3 delta=float3(g[yy*w+xx])-c;
                float dist=(sq(delta.x)*0.5f+sq(delta.y)+sq(delta.z))*inv;
                float weight=quotient(1.0f,1.0f+dist*dist+0.028f*float(dx*dx+dy*dy));
                sum+=delta.yz*weight;
                total+=weight;
            }
        }
        pixel+=rgb(float3(0,sum*quotient(p.gain,total)));
        if(p.stride==1 && x>=3 && x+3<w && y>=3 && y+3<p.h)
            pixel=repair(pixel,g,i,w,p.gain);
    }
    // Base ISO uses the same, original luminance guide for gentle detail.
    if(p.sharp>0) {
        float blur=0;
        for(int dy=-2;dy<=2;dy++) {
            float line=0;
            int j=clamp(y+dy,0,p.h-1)*w;
            for(int dx=-2;dx<=2;dx++) line+=g[j+clamp(x+dx,0,w-1)].x;
            blur+=quotient(line,5.0f);
        }
        float detail=c.x-quotient(blur,5.0f);
        float boost=detail*(abs(detail)>0.1f?p.sharp*0.3f:p.sharp);
        pixel+=max(boost,-max(0.0f,min(min(pixel.r,pixel.g),pixel.b)));
    }
    out[dst]=packed_float3(pixel);
}

// Sensor luminance V18+. All dimensions and offsets here are in pixels.
inline float2 moments(Guide g,int x,int y,int w,int h) {
    float2 total=0;
    for(int dy=-2;dy<=2;dy++) {
        float2 line=0;
        int start=clamp(y+dy,0,h-1)*w;
        for(int dx=-2;dx<=2;dx++) {
            float v=g[start+clamp(x+dx,0,w-1)].x;
            line+=float2(v,v*v);
        }
        total+=line;
    }
    return total*0.04f;
}
inline float mean5(Guide g,int i,int w) {
    float sum=0;
    for(int dy=-2;dy<=2;dy++) {
        float line=0;
        for(int dx=-2;dx<=2;dx++) line+=g[i+dy*w+dx].x;
        sum+=line;
    }
    return sum*0.04f;
}
inline float horizontal(Guide g,int j) {
    return g[j-1].x+2*g[j].x+g[j+1].x;
}
inline float blur3(Guide g,int j,int w) {
    return (horizontal(g,j-w)+2*horizontal(g,j)+horizontal(g,j+w))*0.0625f;
}
inline float energy(Guide g,int i,int step) {
    float c=g[i].x;
    return (sq(g[i-step].x-c)+sq(g[i+step].x-c)+sq(g[i-2*step].x-c)+sq(g[i+2*step].x-c))*0.25f;
}
inline float coherence(float a,float b,float n) {
    float across=max(a,b);
    return saturate(quotient(across-3*min(a,b)-0.20f*n,across+n*0.25f));
}
inline float band(Guide g,int i,int d) {
    return g[i].x-0.5f*(g[i-d].x+g[i+d].x);
}
inline float textureResponse(Guide g,int i,int step,int d,float n,float detail) {
    float a=band(g,i-step,d), b=band(g,i+step,d), c=band(g,i,d);
    if(a*b<=0 || c*a<=0 || c*detail<=0) return 0;
    float shared=min(min(abs(a),abs(b)),abs(c)), s=shared*shared;
    float err=sq(a-b)+sq(c-0.5f*(a+b));
    return min(shared,abs(detail))*quotient(s,s+0.4f*n+err);
}
inline float2 agree3(float a,float b,float c) {
    return float2(2*(b*(a+c)),a*a+2*b*b+c*c);
}
inline float wavelet(Guide g,int i,int w,float low,float noise,float variance,float line,
                     float sharpening,constant Params &p) {
    int dy=2*w;
    float l=blur3(g,i-2,w), r=blur3(g,i+2,w), u=blur3(g,i-dy,w), d=blur3(g,i+dy,w);
    float nw=blur3(g,i-dy-2,w), ne=blur3(g,i-dy+2,w);
    float sw=blur3(g,i+dy-2,w), se=blur3(g,i+dy+2,w);
    float base=(nw+ne+sw+se+2*(l+r+u+d)+4*low)*0.0625f;
    float fine=g[i].x-low, middle=low-base;
    float a=sq(l-low)+sq(r-low), b=sq(u-low)+sq(d-low);
    float c=sq(nw-low)+sq(se-low), e=sq(ne-low)+sq(sw-low);
    float across=max(max(a,b),0.5f*max(c,e)), along=min(min(a,b),0.5f*min(c,e));
    float structure=saturate(quotient(across-2.5f*along,across+0.6f*noise));
    float directional=max(structure,line);
    float ss=max(fine*middle,0.0f), persistent=quotient(ss,ss+0.2f*noise);
    float weak=(1-directional)*(1-persistent);
    float denoise=weak*(quotient(0.10f*fine,1+quotient(fine*fine,3*noise))
                         +quotient(0.04f*middle,1+quotient(middle*middle,noise)));
    float rolloff=quotient(1,1+quotient(across,12*noise));
    float signal=quotient(max(base,0.0f),abs(base)+0.025f);
    float confidence=quotient(1,1+sq(quotient(max(base,0.0f),0.24f)));
    float texture=0.75f*structure+0.25f*persistent;
    float boost=clamp(sharpening,0.0f,0.5f);
    float restore=boost*rolloff*texture*(0.25f+6.4f*signal*confidence)*(middle+0.15f*fine*persistent);
    float edge=quotient(across,across+8*noise);
    float ring=(g[i-2].x+g[i+2].x+g[i-dy].x+g[i+dy].x)*0.25f;
    float residual=(low-ring)-0.6f*middle;
    float diff=0;
    int top=i-2*w-2;
    for(int y=0;y<5;y++) for(int x=0;x<4;x++) {
        int j=top+y*w+x,k=top+x*w+y;
        diff+=sq(g[j].x-g[j+1].x)+sq(g[k].x-g[k+w].x);
    }
    float dr=quotient(diff,40*(variance+0.01f*noise));
    float random=saturate((dr-1.5f)*2);
    float detail=restore*(1-edge)+boost*(0.55f*residual*(1-edge)-0.46f*edge*middle);
    float original=(1-random)*detail-denoise-quotient(random*(0.16f*fine+0.14f*middle),1+quotient(variance,4*noise));
    if(p.grain==0) return original;

    float2 ax=agree3(ne-nw,r-l,se-sw),ay=agree3(sw-nw,d-u,se-ne);
    float aligned=saturate(quotient(ax.x+ay.x,ax.y+ay.y+0.12f*noise));
    float strength=quotient(variance,noise);
    float support=max(aligned,0.6f*line);
    float dark=quotient(1,1+sq(quotient(max(base,0.0f),0.028f)));
    float soft=saturate((1-0.5f*dr-0.30f)*3.6f);
    float spread=quotient(1,1+sq(strength*0.5f));
    float clump=quotient(middle,1+quotient(middle*middle,1.5f*noise));
    float smooth=(1-support)*spread*(dark*0.24f*fine+(0.40f+0.46f*dark)*soft*clump);
    texture=soft*(1-dark)*(1-random)*min(strength*1.8f,1.0f)*(1-0.45f*support);
    restore=boost*spread*(1-edge)*(p.fine*texture*(fine-0.24f*middle)+0.24f*support*middle);
    float result=original+p.grain*(restore-smooth-0.10f*random*((1-support)*spread)*fine);
    float ridge=max(structure*persistent,aligned);
    float independent=saturate((dr-1.14f)*3), noisy=saturate((strength-0.34f)*2.8f);
    float clean=noisy*(1-0.65f*ridge)*independent*(0.05f*middle+0.095f*fine);
    float reinforce=boost*(1-noisy)*(0.42f*fine+0.37f*middle)*(1-0.55f*ridge);
    float filtered=result+p.grain*spread*(1-edge)*(reinforce-clean);
    if(boost==0) return filtered;
    float evidence=quotient(strength,strength+0.22f)*(1-random);
    float gain=p.grain*boost*evidence*(1-edge)*confidence;
    residual=(1.5f*middle+0.65f*fine*persistent)*(0.30f+0.70f*max(ridge,soft*(0.35f+0.65f*persistent)));
    return filtered+quotient(gain*residual,1+quotient(residual*residual,5*noise));
}

inline float nonlocalCorrection(Guide g,int i,int w,float noise,float ratio,float line,float boost) {
    float c=g[i].x;
    if(c<0 || c>=0.6f || ratio>=4) return 0;
    int offsets[]={8,6*w-6,8*w,6*w+6};
    float ac=0,dc=0,total=0;
    for(int a=0;a<4;a++) for(int s=-1;s<=1;s+=2) {
        int j=i+s*offsets[a];
        float delta=g[j].x-c,shift=0,dist=0;
        for(int t=0;t<2;t++) {
            int k=t==0?2:2*w;
            float plus=g[j+k].x-g[i+k].x,minus=g[j-k].x-g[i-k].x;
            shift+=plus+minus;
            dist+=plus*plus+minus*minus;
        }
        float mismatch=quotient(dist+0.5f*delta*delta,4.5f*noise);
        float weight=quotient(1,1+sq(mismatch));
        ac+=weight*(delta-0.25f*shift);
        dc+=weight*0.25f*shift;
        total+=weight;
    }
    float support=quotient(1-0.85f*line,1+sq(ratio));
    float dark=quotient(1,1+sq(quotient(c,0.024f)));
    float fine=0,e=0;
    for(int t=0;t<2;t++) {
        int k=t==0?1:w;
        fine+=2*c-g[i-k].x-g[i+k].x;
        e+=sq(c-g[i-k].x)+sq(c-g[i+k].x);
    }
    float soft=saturate(1-quotient(e,5*noise*(ratio+0.04f)));
    float trust=quotient(total,total+2), amount=min(1.0f,ratio*1.6f);
    float smooth=amount*((0.15f+0.18f*dark)*ac+0.06f*dc);
    float recover=min(boost,0.5f)*trust*(1-dark)*soft*1.45f*(1-0.6f*amount)*fine;
    return support*(quotient(smooth,total+2)+recover);
}

inline float agreement(float c,float a,float b,float n) {
    return saturate(quotient(2*c*(a+b),2*c*c+a*a+b*b+0.28f*n));
}
inline float stroke(Guide g,int i,int t,int d,float n) {
    float a=quotient(band(g,i-t,d)+band(g,i-2*t,d)+band(g,i-3*t,d),3);
    float b=quotient(band(g,i+t,d)+band(g,i+2*t,d)+band(g,i+3*t,d),3);
    float c=band(g,i,d);
    if(a*b<=0 || a*c<=0) return 0;
    float shared=min(min(abs(a),abs(b)),abs(c)),v=shared*shared;
    float other=sq(a-b)+sq(c-0.5f*(a+b));
    float gate=quotient(v,v+0.35f*other+0.18f*n);
    return quotient(copysign(shared,c)*gate,1+quotient(v,4*n));
}
inline float grainCorrection(Guide g,int i,int w,float mean,float low,float noise,float ratio,
                             float sharp,float l,float r,float u,float d) {
    if(mean<0 || mean>=0.24f || ratio>=8) return 0;
    float nw=mean-mean5(g,i-4*w-4,w),ne=mean-mean5(g,i-4*w+4,w);
    float sw=mean-mean5(g,i+4*w-4,w),se=mean-mean5(g,i+4*w+4,w);
    float slope=max(agreement(l-r,nw-ne,sw-se,noise),agreement(u-d,nw-sw,ne-se,noise));
    float ridge=max(agreement(l+r,nw+ne-2*u,sw+se-2*d,noise),agreement(u+d,nw+sw-2*l,ne+se-2*r,noise));
    float directional=max(slope,ridge);
    float broad=0.25f*(l+r+u+d),middle=low-mean,power=l*l+r*r+u*u+d*d;
    float island=quotient(4*broad*broad,power+0.12f*noise);
    float peak=quotient(sq(broad),sq(broad)+0.12f*noise);
    float spread=quotient(1,1+quotient(power,12*noise)+0.2f*ratio*ratio);
    float clump=(1-directional)*spread*island*peak;
    float damp=clump*(0.37f*broad+0.17f*middle);
    float signal=quotient(sq(mean),sq(mean)+3*noise);
    float gain=clamp(sharp,0.0f,0.5f)*signal*quotient(1-ratio*0.125f,1+quotient(power,16*noise));
    float detail=0.32f*broad+0.78f*middle;
    float evidence=quotient(power,power+0.025f*noise);
    float restore=quotient(gain*evidence*(0.6f+0.4f*directional)*detail,1+quotient(sq(detail),4*noise));
    float fine=g[i].x-low;
    float fw=quotient(quotient(signal*noise,noise+0.000006f)*power,power+0.12f*noise);
    float texture=quotient(gain*fw*(0.62f+0.68f*directional)*fine,1+quotient(sq(fine),noise));
    float dark=quotient(1,1+sq(quotient(mean-0.75f*broad,0.010f)));
    float floorTerm=quotient(quotient(dark*(1-0.25f*directional),1+quotient(power,28*noise))
                     *(0.38f*fine+0.36f*middle+0.29f*broad)*power,power+0.1f*noise);
    if(sharp<=0) return (-damp-floorTerm)*(1-quotient(mean,0.24f))*(1-ratio*0.125f);
    float x=stroke(g,i,1,w*2,noise),y=stroke(g,i,w,2,noise);
    ridge=abs(x)==abs(y)?0.5f*(x+y):(abs(x)>abs(y)?x:y);
    float lines=clamp(sharp,0.0f,0.5f)*1.9f*ridge*signal;
    return (restore+texture+lines-damp-floorTerm)*(1-quotient(mean,0.24f))*(1-ratio*0.125f);
}

kernel void luma_pass(Guide g [[buffer(0)]], device packed_float3* out [[buffer(1)]],
                      constant Params &p [[buffer(2)]], uint2 pos [[thread_position_in_grid]]) {
    int x=pos.x,y=pos.y+p.first,w=p.w;
    if(x>=w || int(pos.y)>=p.rows) return;
    int i=y*w+x,dst=int(pos.y)*w+x;
    int border=min(min(x,w-1-x),min(y,p.h-1-y));
    float2 sums=moments(g,x,y,w,p.h);
    float mean=sums.x,variance=max(0.0f,sums.y-mean*mean);
    float detail=g[i].x-mean;
    float n=p.scale*(0.000004f+0.00085f*saturate(mean)),ratio=quotient(variance,n);
    float smooth=quotient(p.gain,1+0.65f*ratio*ratio),line=0;
    if(ratio>0.1f && border>=2) {
        line=max(coherence(energy(g,i,1),energy(g,i,w),n),coherence(energy(g,i,w-1),energy(g,i,w+1),n));
        smooth*=1-line;
    }
    float boost=max(p.sharp,0.0f)*(abs(detail)>0.1f?0.3f:1.0f);
    float delta=detail*(boost*(1-smooth)-0.32f*smooth);
    if(border>=2) {
        float low=blur3(g,i,w);
        float ring=(g[i-2].x+g[i+2].x+g[i-2*w].x+g[i+2*w].x)*0.25f;
        delta+=smooth*(0.18f*(low-ring)-0.28f*(low-mean));
        delta+=0.12f*smooth*(low-ring);
        float gate=quotient(1,1+ratio*0.10f);
        float adj=(g[i-1].x+g[i+1].x+g[i-w].x+g[i+w].x)*0.25f;
        delta-=0.11f*p.gain*(1-line)*gate*(g[i].x-adj);
        delta+=0.60f*boost*p.gain*line*gate*detail;
        if(boost>0 && ratio>0.1f) {
            float tex=max(textureResponse(g,i,w,2,n,detail),textureResponse(g,i,1,2*w,n,detail));
            delta+=1.35f*min(boost,0.5f)*p.gain*gate*copysign(tex,detail);
        }
        if(p.wavelet>0 && border>=3) delta+=p.wavelet*wavelet(g,i,w,low,n,variance,line,boost,p);
        if(p.grain>0 && border>=10) delta+=p.grain*nonlocalCorrection(g,i,w,n,ratio,line,boost);
        if(border>=6 && ratio<8) {
            float l=mean-mean5(g,i-4,w),r=mean-mean5(g,i+4,w);
            float u=mean-mean5(g,i-4*w,w),d=mean-mean5(g,i+4*w,w);
            float broad=l+r+u+d,contrast=l*l+r*r+u*u+d*d;
            float flat=quotient(1,1+quotient(contrast,1.5f*n));
            delta-=0.32f*smooth*flat*(0.25f*broad);
            if(p.grain>0) {
                delta+=p.grain*grainCorrection(g,i,w,mean,low,n,ratio,boost,l,r,u,d);
                float slope=sq(l-r)+sq(u-d);
                float support=min(1.0f,quotient(slope,contrast+0.08f*n));
                float spread=quotient(1,1+ratio*ratio);
                if(boost>0) {
                    float signal=quotient(contrast,contrast+0.50f*n);
                    float falloff=quotient(1-ratio*0.125f,1+quotient(contrast,9*n));
                    float gain=min(boost,0.5f)*p.grain*support*signal*falloff;
                    delta+=gain*0.50f*(0.25f*broad);
                }
                delta+=p.grain*flat*spread*0.25f*broad*(min(boost,0.5f)*4*support-0.35f*(1-support));
            }
        }
    }
    float3 pixel=out[dst];
    out[dst]=packed_float3(pixel+max(delta,-max(0.0f,min(min(pixel.r,pixel.g),pixel.b))));
}

// The coarse grid stores (Y, Cb / (Y+epsilon), Cr / (Y+epsilon)).
// Cells and the final joint upsampling use the same color distance.
inline float affinity(float3 a, float3 b, float invRange) {
    float dy=quotient(a.x-b.x,abs(a.x)+abs(b.x)+0.012f);
    float dist=9*dy*dy+invRange*(sq(a.y-b.y)+sq(a.z-b.z));
    return quotient(1,1+dist*dist);
}
kernel void grid_pass(Guide grid [[buffer(0)]], device packed_float3* out [[buffer(1)]],
                      constant Params &p [[buffer(2)]], uint2 pos [[thread_position_in_grid]]) {
    int x=pos.x,y=pos.y+p.first;
    if(x>=p.w || int(pos.y)>=p.rows) return;
    float3 c=grid[y*p.w+x];
    float2 sum=0;
    float total=1;
    for(int dy=-2;dy<=2;dy++) {
        int yy=y+p.stride*dy;
        if(yy<0 || yy>=p.h) continue;
        for(int dx=-2;dx<=2;dx++) {
            int xx=x+p.stride*dx;
            if(xx<0 || xx>=p.w || (dx==0 && dy==0)) continue;
            float3 n=grid[yy*p.w+xx];
            float weight=quotient(affinity(c,n,p.sigma),1+0.35f*float(dx*dx+dy*dy));
            sum+=(n.yz-c.yz)*weight;
            total+=weight;
        }
    }
    out[int(pos.y)*p.w+x]=packed_float3(c.x,c.y+quotient(sum.x,total),c.z+quotient(sum.y,total));
}

kernel void upsample_pass(Guide grid [[buffer(0)]], device packed_float3* out [[buffer(1)]],
                          constant Params &p [[buffer(2)]], uint2 pos [[thread_position_in_grid]]) {
    int x=pos.x,y=pos.y+p.first;
    if(x>=p.w || int(pos.y)>=p.rows) return;
    int i=int(pos.y)*p.w+x;
    float3 pixel=out[i];
    float l=0.299f*pixel.r+0.587f*pixel.g+0.114f*pixel.b;
    if(l<=0 || l>=0.9f) return;
    float cb=-0.168736f*pixel.r-0.331264f*pixel.g+0.5f*pixel.b;
    float cr=0.5f*pixel.r-0.418688f*pixel.g-0.081312f*pixel.b;
    float norm=quotient(1,l+0.006f);
    float3 c=float3(l,cb*norm,cr*norm);
    float2 delta=0;
    float2 location=max((float2(x,y)+0.5f)*0.25f-0.5f,0.0f);
    int2 cell=int2(location);
    float2 t=location-float2(cell);
    int cols=(p.w+3)/4;
    for(int dx=0;dx<2;dx++) for(int dy=0;dy<2;dy++) {
        int xx=min(cell.x+dx,cols-1), yy=min(cell.y+dy,p.h-1);
        float3 n=grid[yy*cols+xx];
        float weight=(dx?t.x:1-t.x)*(dy?t.y:1-t.y)*affinity(c,n,p.sigma);
        delta+=weight*(n.yz-c.yz);
    }
    float gain=p.gain*(l+0.006f)*min((0.9f-l)*4,1.0f);
    out[i]=packed_float3(pixel+rgb(float3(0,delta*gain)));
}

kernel void adaptive_pass(Guide g [[buffer(0)]], device packed_float3* out [[buffer(1)]],
                          constant Params &p [[buffer(2)]], uint2 pos [[thread_position_in_grid]]) {
    int x=pos.x,y=pos.y+p.first,w=p.w;
    if(x>=w || int(pos.y)>=p.rows) return;
    int margin=min(min(x,w-1-x),min(y,p.h-1-y));
    if(margin<6) return;
    int i=y*w+x,dst=int(pos.y)*w+x;
    float3 c=g[i],pixel=out[dst];
    float peak=max(max(pixel.r,pixel.g),pixel.b);
    if(c.x<0 || c.x>=0.18f || peak>=0.35f || min(min(pixel.r,pixel.g),pixel.b)<=0) return;
    float noise=p.scale*(0.000004f+0.00085f*c.x);
    float total=1;
    float2 sum=0;
    int offsets[]={6,6*w,4*w+4,4*w-4};
    for(int k=0;k<4;k++) {
        float3 a=float3(g[i-offsets[k]])-c,b=float3(g[i+offsets[k]])-c;
        float da=quotient(0.12f*a.x*a.x+2.5f*(a.y*a.y+a.z*a.z),noise);
        float db=quotient(0.12f*b.x*b.x+2.5f*(b.y*b.y+b.z*b.z),noise);
        float weight=quotient(1,1+sq(max(da,db)));
        sum+=weight*(a.yz+b.yz);
        total+=2*weight;
    }
    float fade=min(float(margin-5)*0.25f,1.0f);
    float k=quotient(p.gain*fade*(1-quotient(c.x,0.18f))*(1-quotient(peak,0.35f)),total);
    float dg=-0.299f*sum.x-0.114f*sum.y;
    float3 delta=float3(sum.x+dg,dg,sum.y+dg);
    for(int j=0;j<3;j++) if(delta[j]*k < -pixel[j]) k=quotient(-pixel[j],delta[j]);
    out[dst]=packed_float3(pixel+k*delta);
}
