# Generates the frontend's menu sounds beside this script: 48 kHz, 16-bit stereo.
# Run: python3 resources/sounds/generate.py (needs numpy).
import os
import wave

import numpy as np

OUT = os.path.dirname(os.path.abspath(__file__))
SR=48000; rng=np.random.default_rng(677)
N={'C4':261.63,'G3':196.0,'A3':220.0,'D4':293.66,'E4':329.63,'G4':392.0,'A4':440.0,'D5':587.33,'E5':659.26,'G5':783.99,'A5':880.0,'B5':987.77,'D6':1174.66,'G6':1567.98}
def T(ms): return np.arange(int(SR*ms/1000))/SR
def env(t,att,dec): return np.minimum(t/(att/1000),1)*np.exp(-np.maximum(t-att/1000,0)/(dec/1000))
def bp(x,lo,hi):
    X=np.fft.rfft(x); f=np.fft.rfftfreq(len(x),1/SR); X*=1/(1+(f/hi)**8)**.5*(1/(1+(lo/np.maximum(f,1))**8)**.5); return np.fft.irfft(X,len(x))
def soft(f,ms,dec=22,v=1.0):            # mallet on wood: fundamental, 4th partial that dies fast, felt noise
    t=T(ms); y=np.sin(2*np.pi*f*t)*env(t,1.5,dec)+.22*np.sin(2*np.pi*3.93*f*t)*env(t,1,dec*.28)*(3.93*f<5000)
    y+=.10*bp(rng.standard_normal(len(t)),300,2500)*env(t,.6,3); return v*y
def seq(ms,*parts):
    y=np.zeros(int(SR*ms/1000))
    for at,p in parts:
        i=int(SR*at/1000); m=min(len(p),len(y)-i); y[i:i+m]+=p[:m]
    return y
S={
'soft':{
 'move':seq(42,(0,soft(N['A5'],42,9))),
 'select':seq(95,(0,soft(N['D5'],95,16,.75)),(28,soft(N['G5'],67,20))),
 'back':seq(95,(0,soft(N['G5'],95,14,.75)),(28,soft(N['D5'],67,20))),
 'switch_on':seq(85,(0,soft(N['G5'],40,7,.6)),(38,soft(N['D6'],47,11))),
 'switch_off':seq(85,(0,soft(N['D6'],40,7,.6)),(38,soft(N['G5'],47,11))),
 'success':seq(340,(0,soft(N['D5'],300,38,.8)),(75,soft(N['G5'],260,42,.9)),(150,soft(N['B5'],190,50))),
 'error':seq(165,(0,soft(N['D4'],80,20)),(75,soft(N['A3'],90,24)))}}
def aw(x):                                 # A-weighted, loudest 30 ms window, dBFS
    n=len(x)+4800; X=np.fft.rfft(x,n); f=np.maximum(np.fft.rfftfreq(n,1/SR),1); f2=f*f
    a=12194**2*f2**2/((f2+20.6**2)*np.sqrt((f2+107.7**2)*(f2+737.9**2))*(f2+12194**2))*1.2589
    y=np.fft.irfft(X*a,n); w=1440; c=np.cumsum(np.r_[0,y*y]); return 10*np.log10(((c[w:]-c[:-w])/w).max()+1e-12)
REL={'move':-9,'select':0,'back':-1,'switch_on':-3,'switch_off':-3,'success':0,'error':-1}; BASE=-22
LIM={'move':(30,60),'select':(70,110),'back':(70,110),'switch_on':(60,100),'switch_off':(60,100),'success':(250,350),'error':(130,180)}
bad=0
for s,d in S.items():
    for k,y in d.items():
        m=int(SR*.006); y=y.copy(); y[-m:]*=np.cos(np.linspace(0,np.pi/2,m))**2; y[0]=y[-1]=0
        y*=10**((BASE+REL[k]-aw(y))/20); p=np.round(y*32767).astype(np.int16)
        w=wave.open(os.path.join(OUT, k + '.wav'),'wb'); w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR); w.writeframes(np.repeat(p,2).tobytes())
        X=np.abs(np.fft.rfft(y,48000))**2; c=np.cumsum(X)/X.sum(); lo,hi=np.searchsorted(c,.05),np.searchsorted(c,.95); pk=20*np.log10(abs(p).max()/32767); ms=len(p)/48
        ok=LIM[k][0]<=ms<=LIM[k][1] and pk<-3 and p[0]==0==p[-1] and lo>=140 and hi<=5000 and abs(aw(p/32767)-BASE-REL[k])<.3; bad+=not ok
        print(f'{s:11}{k:11}{ms:5.0f} ms  peak {pk:6.1f} dB  loud {aw(p/32767):6.1f}  90% energy {lo:4d}-{hi:4d} Hz  main {X.argmax():4d}  {"ok" if ok else "FAIL"}')
print('failures',bad)
