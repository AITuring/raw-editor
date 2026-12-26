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
inline float pow7(float x) { float x2 = x * x; return (x * x2) * (x2 * x2); }
inline float gradientTurn(float x, float y, float u, float v, float variance) {
    float dot = x * u + y * v;
    float inner = x * x + y * y;
    float outer = u * u + v * v;
    return quotient(max(inner - dot, 0.0f), inner + outer + variance);
}
inline float shadowNoiseWeight(float ringPowerVal, float gradPower, float variance) {
    float structure = quotient(ringPowerVal + gradPower, variance);
    return quotient(1.0f, 1.0f + fourth(quotient(structure, 3.0f)));
}
inline float isolatedPeak(float mid, float variance) {
    float power = mid * mid;
    return quotient(mid * max(power - 4.0f * variance, 0.0f), power + variance);
}
inline float radialPeak(thread const float inner[8], thread const float outer[8], float mid, float variance) {
    float lo = INFINITY;
    float hi = -INFINITY;
    for (int k = 0; k < 8; k++) {
        float slope = inner[k] - outer[k];
        lo = min(lo, slope);
        hi = max(hi, slope);
    }
    float common = max(lo, 0.0f) + min(hi, 0.0f);
    float matched = max(common * mid, 0.0f);
    return quotient(common * matched, matched + 0.10f * variance);
}
inline float strokeCorrection(Guide g, int i, int w, float local, float variance, float gain) {
    float detail = 0.0f;
    float along = 0.0f;
    int tangents[4] = {3 * w, 3, 2 * w - 2, 2 * w + 2};
    int normals[4] = {3, 3 * w, 2 * w + 2, 2 * w - 2};
    for (int k = 0; k < 4; k++) {
        int t = tangents[k], n = normals[k];
        float left = box3(g, i - t, w);
        float a = left - 0.5f * (box3(g, i - t - n, w) + box3(g, i - t + n, w));
        float right = box3(g, i + t, w);
        float b = right - 0.5f * (box3(g, i + t - n, w) + box3(g, i + t + n, w));
        float c = box3(g, i - 2 * t, w) - 0.5f * (box3(g, i - 2 * t - n, w) + box3(g, i - 2 * t + n, w));
        float d = box3(g, i + 2 * t, w) - 0.5f * (box3(g, i + 2 * t - n, w) + box3(g, i + 2 * t + n, w));
        float nearVal = a + b;
        float farVal = c + d;
        float paired = quotient(2.0f * max(a * b, 0.0f), a * a + b * b + 0.3f * variance);
        float pwr = nearVal * nearVal + farVal * farVal;
        float repeated = quotient(2.0f * max(nearVal * farVal, 0.0f), pwr + 0.5f * variance);
        float weight = quotient(repeated * paired, 1.0f + quotient(0.2f * pwr, variance));
        float falloff = 0.5f * (box3(g, i - n, w) + box3(g, i + n, w))
                      - 0.5f * (box3(g, i - 2 * n, w) + box3(g, i + 2 * n, w));
        float agr = quotient(2.0f * max(nearVal * falloff, 0.0f),
                             nearVal * nearVal + falloff * falloff + 0.2f * variance);
        detail += weight * 0.06f * nearVal * agr;
        detail += 0.5f * weight * (0.013f * nearVal + 0.040f * farVal);
        along += weight * (0.5f * (left + right) - local);
    }
    return gain * detail + 0.049f * along;
}
struct ContrastChange {
    float fine;
    float coarse;
};
inline float guideDelta(Guide g, int k) {
    return g[k].y - g[k].x;
}
inline ContrastChange contrastChange(Guide g, int i, int w) {
    float nearVal = (guideDelta(g, i - 1) + guideDelta(g, i + 1)
                   + guideDelta(g, i - w) + guideDelta(g, i + w)) * 0.25f;
    float centerVal = quotient(guideDelta(g, i) + 4.0f * nearVal
                             + guideDelta(g, i - w - 1) + guideDelta(g, i + w - 1)
                             + guideDelta(g, i - w + 1) + guideDelta(g, i + w + 1), 9.0f);
    float farCross = (guideDelta(g, i - 4) + guideDelta(g, i + 4)
                    + guideDelta(g, i - 4 * w) + guideDelta(g, i + 4 * w)) * 0.25f;
    return ContrastChange{guideDelta(g, i) - nearVal, centerVal - farCross};
}
inline float contrastExcess(float coarse, float mid, float variance) {
    float projection = max(coarse * mid, 0.0f);
    return quotient(coarse * projection, projection + 0.04f * variance);
}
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
inline float relativeV27Noise(constant Params &p, float signal) {
    const float bins[] = {0.003f,0.006f,0.012f,0.024f,0.048f,0.096f,0.192f};
    if (signal<=bins[0]) return p.v27_profile[0];
    for(int j=1;j<7;j++) {
        if(signal<=bins[j]) {
            float t=quotient(signal-bins[j-1],bins[j-1]);
            return p.v27_profile[j-1]+t*(p.v27_profile[j]-p.v27_profile[j-1]);
        }
    }
    return p.v27_profile[6];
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
                    if(p.version>=27) {
                        float v27Ratio=relativeV27Noise(p,mean);
                        float excessNoise=max(v27Ratio-ratio,0.0f);
                        float excessGate=quotient(excessNoise,excessNoise+1.0f);
                        float v27Variance=noise*v27Ratio;
                        float v27Support=quotient(strength,strength+0.5f*v27Ratio);
                        float v27Step=agreement(right-left,bottom-top,r-l,d-u,v27Variance);
                        float v27RidgeDir=agreement((left+right-top-bottom)*0.25f,(a+e-b-c)*0.25f,
                            (l+r-u-d)*0.25f,(nw+se-ne-sw)*0.25f,0.15f*v27Variance);
                        float farVal=(box3(g,i-6,w)+box3(g,i+6,w)+box3(g,i-6*w,w)+box3(g,i+6*w,w)
                                     +box3(g,i-4*w-4,w)+box3(g,i-4*w+4,w)+box3(g,i+4*w-4,w)+box3(g,i+4*w+4,w))*0.125f;
                        float wide=mean-farVal;
                        float v27Proj=max(wide*(mid+fine+change),0.0f);
                        float v27Clump=wide*quotient(v27Proj,v27Proj+0.05f*v27Variance)*(1.0f-coherence);
                        float repeat=gradientTurn(right-left,bottom-top,r-l,d-u,v27Variance);
                        float strokes=gain*mid*repeat*v27Support*shadow*(1.0f-coherence*0.6f);
                        float v27Weave=gain*shadow*support*(inner-0.32f*mid)*(1.0f-coherence);
                        float taper=quotient(1.0f,1.0f+0.8f*powerRatio+0.4f*relative);
                        float v27Grain=flatness*fine*fineGate*weak*(1.0f-v27RidgeDir);
                        float v27Balance=flatness*mid*(isolated-0.7f*gain*weak);
                        float v27Overshoot=gain*coherence*step*halo;
                        float across=strokeCorrection(g,i,w,center,v27Variance,gain);
                        float energy=powerRatio*powerRatio;
                        float v27Texture=quotient(energy,energy+0.75f)*(1.0f-coherence);
                        float v27Along=quotient(across*(1.0f-coherence),1.0f+0.03f*powerRatio+0.08f*relative);
                        float grainCorr=-0.06f*v27Grain-0.03f*v27Balance;
                        float ringCorr=-0.11f*v27Clump+(0.17f*strokes+0.15f*v27Weave)*taper*(1.0f+0.15f*p.fine);
                        float shortTerm=0.037f*v27Support*(mid-1.6f*inner)*shadow;
                        float v27Trim=0.011f*mid*coherence*coherence;
                        float bands=quotient(gain*(shortTerm-v27Trim),1.0f+0.2f*relative+0.2f*powerRatio);
                        float v27Floor=0.016f*pow7(dark);
                        float noiseWeight=shadowNoiseWeight(power,quotient(trace,32.0f),variance);
                        float sensorWeight=shadowNoiseWeight(power,quotient(trace,32.0f),v27Variance);
                        float peaks=flatness*(v27Floor*mid*isolated+0.02f*isolatedPeak(mid,variance));
                        float v27Delta=sensorWeight*((1.0f-v27Texture)*grainCorr+v27Along-peaks)
                            +noiseWeight*((1.0f-v27Texture)*ringCorr+bands)
                            -0.06f*(1.0f-v27Texture)*v27Overshoot;
                        float axial=v27RidgeDir*(1.0f-coherence)*shadow*gain;
                        float v27Ridge=0.025f*(1.0f-flatness)*axial*inner;
                        float innerRing[8]={left,right,top,bottom,a,b,c,e};
                        float outerRing[8]={l,r,u,d,nw,ne,sw,se};
                        float spot=radialPeak(innerRing,outerRing,mid,variance);
                        float applied1=prior+change+v27Delta;
                        float proj1=max(applied1*mid,0.0f);
                        float excess=quotient(gain*coherence*step*applied1*proj1,proj1+0.05f*variance);
                        float spotScale=0.13f+0.22f*excessGate;
                        float proposed=v27Delta+sensorWeight*(v27Ridge-spotScale*spot)-0.024f*excess;
                        float applied2=prior+change+proposed;
                        float lost=max(-applied2*mid,0.0f);
                        float recover=quotient(-applied2*lost,lost+0.04f*v27Variance);
                        float reliable=coherence*coherence*v27RidgeDir*(1.0f-v27Step);
                        float v27Detail=0.5f*reliable*coherence*coherence;
                        change+=proposed+gain*v27Detail*recover;
                        ContrastChange prev=contrastChange(g,i,w);
                        float structure=1.0f-noiseWeight;
                        float sensorStructure=1.0f-sensorWeight;
                        float crossing=v27RidgeDir*(1.0f-coherence)*(1.0f-v27Step);
                        float shortCorr=0.024f*sensorStructure*(mid-inner)+0.04f*prev.fine;
                        float broadCorr=(0.036f+0.024f*excessGate)*structure*(1.0f-0.5f*dark)*contrastExcess(prev.coarse,mid,variance);
                        change+=gain*(crossing*dark*shortCorr-broadCorr);
                    }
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
