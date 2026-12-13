// High-ISO refinement. This is compiled together with denoise.metal.
// The guide carries the original luma, current luma and horizontal box sum / 9.
// Every read uses the immutable guide, including the ten-row strip halo.
inline float box3(Guide g, int i, int w) {
    return g[i-w].z + g[i].z + g[i+w].z;
}
inline float ringPower(float a, float b, float mean) {
    return sq(a-mean) + sq(b-mean);
}
inline float agreement(float x, float y, float u, float v, float floorPower) {
    return quotient(2*max(x*u+y*v,0.0f), x*x+y*y+u*u+v*v+floorPower);
}
inline float fourth(float x) { return sq(sq(x)); }
inline float relativeNoise(constant Params &p, float signal) {
    const float bins[] = {0.003f,0.006f,0.012f,0.024f,0.048f,0.096f,0.192f};
    if (signal<=bins[0]) return p.profile[0];
    for(int j=1;j<7;j++) {
        if(signal<=bins[j]) {
            float t=quotient(signal-bins[j-1],bins[j-1]);
            return p.profile[j-1]+t*(p.profile[j]-p.profile[j-1]);
        }
    }
    return p.profile[6];
}

kernel void detail_pass(Guide g [[buffer(0)]], device packed_float3* out [[buffer(1)]],
                        constant Params &p [[buffer(2)]], uint2 pos [[thread_position_in_grid]]) {
    int w=p.w, x=pos.x, y=int(pos.y)+p.first;
    if(x>=w || int(pos.y)>=p.rows) return;
    int margin=min(min(x,w-1-x),min(y,p.h-1-y));
    if(margin<7) return;
    int i=y*w+x, dst=int(pos.y)*w+x;
    float3 pixel=out[dst];
    float peak=max(max(pixel.r,pixel.g),pixel.b);
    if(peak>=0.36f) return;
    float center=box3(g,i,w);
    if(center<0 || center>=0.32f) return;

    float l=box3(g,i-4,w), r=box3(g,i+4,w);
    float u=box3(g,i-4*w,w), d=box3(g,i+4*w,w);
    float nw=box3(g,i-3*w-3,w), ne=box3(g,i-3*w+3,w);
    float sw=box3(g,i+3*w-3,w), se=box3(g,i+3*w+3,w);
    float mean=(l+r+u+d+nw+ne+sw+se)*0.125f;
    float power=(ringPower(l,r,mean)+ringPower(u,d,mean)
                +ringPower(nw,se,mean)+ringPower(ne,sw,mean))*0.125f;
    float noise=p.scale*(0.000004f+0.00085f*max(mean,0.0f));
    float mid=center-mean, fine=g[i].y-center, gain=p.gain;
    // Preserve the CPU's ordered tensor accumulation and division rounding.
    float xx=0,xy=0,yy=0;
    int offsets[]={-4*w-4,-4*w,-4*w+4,-4,4,4*w-4,4*w,4*w+4};
    for(int k=0;k<8;k++) {
        int j=i+offsets[k];
        float gx=box3(g,j+2,w)-box3(g,j-2,w);
        float gy=box3(g,j+2*w,w)-box3(g,j-2*w,w);
        xx+=gx*gx;
        yy+=gy*gy;
        xy+=gx*gy;
    }
    float trace=xx+yy;
    float strength=quotient(trace,32*noise);
    float coherence=quotient(sq(xx-yy)+4*xy*xy,sq(trace+noise));
    float supported=quotient(sq(strength),sq(0.48f)+sq(strength));
    float texture=supported*(1-coherence), edge=supported*coherence;
    float rolloff=quotient(1,1+0.1f*strength);
    float relative=quotient(mid*mid,noise);
    float weak=quotient(1,1+0.8f*relative);
    float isolated=quotient(mid*mid,mid*mid+0.18f*noise);
    float fineGate=quotient(1,1+quotient(0.5f*fine*fine,noise));
    float dark=quotient(1,1+sq(quotient(mean,0.015f)));
    float shadow=quotient(1,1+sq(quotient(mean,0.052f)));
    float flatness=quotient(1-supported,1+quotient(0.6f*power,noise));
    float balance=(0.92f*gain*weak*fineGate-(0.21f+0.33f*gain)*isolated-0.15f)*mid;
    float grain=flatness*(balance-(0.30f*mid+0.06f*fine)*dark);
    float prior=g[i].y-g[i].x, projection=max(prior*(mid+fine),0.0f);
    float halo=quotient(prior*projection,projection+0.05f*noise);
    float suppress=0.70f*gain*edge*halo+(0.025f+0.14f*(1-shadow))*fine*fineGate*(1-0.7f*coherence);
    float restore=quotient(gain*0.30f*shadow*texture*(mid+0.38f*fine),1+0.07f*relative);
    float change=grain+(restore-suppress)*rolloff;
    if(p.version>=20) {
        float contrast=quotient(0.12f*gain*texture*shadow*(1-coherence)*(mid+0.95f*fine),1+0.1f*relative);
        float trim=0.06f*edge*fine*fineGate;
        float residual=flatness*mid*(0.34f*gain*weak*fineGate-0.22f*isolated);
        change+=(contrast-trim+residual)*rolloff;
    }
    if(p.version>=22) {
        float directional=quotient(edge*coherence*strength,strength+3);
        change-=quotient(0.45f*gain*directional*halo,1+quotient(power,0.0025f));
        change-=0.13f*flatness*fineGate*(fine+0.35f*(mid+change));
    }
    if(p.version>=23) {
        float ratio=relativeNoise(p,mean), variance=noise*ratio;
        float powerRatio=quotient(power,variance);
        float support=quotient(strength,strength+0.5f*ratio);
        float textureGain=quotient(shadow*support*(1-coherence)*(1-0.55f*coherence)
            *quotient(powerRatio,powerRatio+1.2f),1+strength*0.15f+quotient(mid*mid,variance)*0.22f);
        float quiet=quotient(flatness*precise::sqrt(ratio),1+powerRatio);
        change+=0.44f*gain*textureGain*(mid+0.5f*fine)-0.10f*quiet*(mid+fine*fineGate)
            -0.16f*(1-shadow*shadow)*(fine*fineGate+0.45f*gain*halo);
        float left=box3(g,i-2,w),right=box3(g,i+2,w);
        float top=box3(g,i-2*w,w),bottom=box3(g,i+2*w,w);
        float inner=(left+right+top+bottom)*0.25f-mean;
        if(p.fine>0 || p.version>=24)
            change+=quotient(0.38f*flatness*weak,1+2*relative)*gain*shadow*inner*p.fine;
        if(p.version>=24) {
            float innerPower=quotient(inner*inner,variance), patch=flatness*(1-coherence);
            float black=quotient(0.38f*patch,1+sq(fourth(quotient(mean,0.009f))));
            if(p.version>=25) black+=quotient(0.50f*patch,1+sq(fourth(quotient(mean,0.011f))));
            change-=black*mid*isolated;
            float grainBalance=patch*(quotient(gain*(0.5f+0.17f*p.fine+0.25f*fourth(dark))*inner,
                1+12*innerPower)-0.08f*mid-(p.version>=25 ? 0.40f : 0.16f)*fine*fineGate);
            float horiz=0.5f*(g[i-2].y+g[i+2].y)-g[i].y;
            float vert=0.5f*(g[i-2*w].y+g[i+2*w].y)-g[i].y;
            float diag=0.25f*(g[i-2*w-2].y+g[i+2*w+2].y-g[i+2*w-2].y-g[i-2*w+2].y);
            float tangent=quotient(yy*horiz+xx*vert-xy*diag,trace+noise);
            float oriented=quotient(quotient(coherence*strength,strength+0.12f),1+powerRatio*0.16f);
            float along=quotient(0.3f*oriented*(tangent+gain*(quotient(0.7f*mid,1+0.5f*powerRatio)-1.4f*halo)),1+relative);
            float detail=gain*mid*(0.16f*textureGain+quotient(0.5f*fourth(dark)*support,1+relative+powerRatio*0.2f));
            change+=grainBalance+along+detail;
            if(p.version>=25) {
                float rebalance=0.22f*mid*(gain*weak-isolated);
                float faint=quotient(0.45f*p.fine*gain*shadow*inner,1+12*innerPower);
                float contour=quotient(0.42f*oriented*coherence*mid,1+relative+powerRatio);
                change+=flatness*(rebalance+faint)+gain*(contour-0.06f*edge*halo)+0.30f*detail;
                if(p.version>=26) {
                    float a=box3(g,i-2*w-2,w),b=box3(g,i-2*w+2,w);
                    float c=box3(g,i+2*w-2,w),e=box3(g,i+2*w+2,w);
                    float step=agreement(right-left,bottom-top,r-l,d-u,variance);
                    float ridge=agreement((left+right-top-bottom)*0.25f,(a+e-b-c)*0.25f,
                        (l+r-u-d)*0.25f,(nw+se-ne-sw)*0.25f,0.15f*variance);
                    float applied=prior+change,loss=max(-mid*applied,0.0f);
                    float alignment=coherence+0.30f*(1-coherence)*(1-dark)*p.fine;
                    float line=0.9f*ridge*quotient(-applied*loss,loss+0.04f*variance)*alignment;
                    float weave=quotient(0.01f*shadow*(1-coherence)*ridge*mid*strength,strength+0.3f);
                    float overshoot=0.04f*coherence*step*halo;
                    float unsupported=flatness*(1-ridge)*(1-step);
                    float clump=0.12f*(mid+fine+change)*fourth(dark)+0.1f*mid*(isolated-gain*weak);
                    change+=gain*(line+weave-overshoot)-unsupported*(0.22f*fine*fineGate*weak+clump);
                }
                float limit=abs(mid)+abs(fine);
                change=clamp(change,-limit,limit);
            }
        }
    }
    float border=min(float(margin-6)*0.25f,1.0f);
    float headroom=1-clamp(quotient(peak-0.12f,0.24f),0.0f,1.0f);
    float delta=max(change*p.grain*border*headroom*(1-quotient(center,0.32f)),
                    -max(min(min(pixel.r,pixel.g),pixel.b),0.0f));
    out[dst]=packed_float3(pixel+delta);
}
