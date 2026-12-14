// exact (BigInt) directed-rounding FP ops, independent of fpu.mjs
const f=new Float64Array(1), u=new BigUint64Array(f.buffer);
const MAXD=1.7976931348623157e308;
function dec(x){ f[0]=x; const b=u[0]; const s=b>>63n?-1n:1n; const e=Number((b>>52n)&0x7ffn); let m=b&((1n<<52n)-1n); let ex; if(e===0){ex=-1074;} else {m|=1n<<52n; ex=e-1075;} return {m:s*m, e:ex}; }
// round rational p/q (q>0) to double under mode
function roundRat(p,q,mode){
  if(p===0n) return 0;
  const neg=p<0n; let P=neg?-p:p;
  // find e such that 2^52 <= P/q*2^-e... compute floor(log2(P/q))
  let lg = P.toString(2).length - q.toString(2).length; // approx
  let e2=lg-52; // want mant = P/(q*2^e2) in [2^52,2^53)
  const mantOf=(e)=>{ let n=P,d=q; if(e>=0) d<<=BigInt(e); else n<<=BigInt(-e); return {n,d}; };
  for(;;){ const {n,d}=mantOf(e2); const m=n/d; if(m>=(1n<<53n)) e2++; else if(m<(1n<<52n)) e2--; else break; }
  if (e2 < -1074) e2=-1074;
  const {n,d}=mantOf(e2); let m=n/d; const rem=n-m*d; // exact: mant=m + rem/d
  const twice=rem*2n;
  let up=false;
  if(rem!==0n){
    if(mode===0) up = twice>d || (twice===d && (m&1n)===1n);
    else if(mode===1) up = neg;      // toward -inf: magnitude up if negative
    else if(mode===2) up = !neg;     // toward +inf
    else up=false;                    // toward zero
  }
  if(up) m+=1n;
  // value = m * 2^e2
  let val; const bits=m.toString(2).length;
  if (e2+bits > 1024) { // overflow
    const toInf = mode===0 || (mode===1&&neg) || (mode===2&&!neg);
    return neg ? (toInf?-Infinity:-MAXD) : (toInf?Infinity:MAXD);
  }
  val=Number(m)*Math.pow(2,e2); // m<=2^53 exact; pow exact except extremes
  return neg?-val:val;
}
const fin=(x)=>Number.isFinite(x);
export const exactFP={
 addR(a,b,mode){ if(!fin(a)||!fin(b)) return a+b; const A=dec(a),B=dec(b); const e=Math.min(A.e,B.e); const p=(A.m<<BigInt(A.e-e))+(B.m<<BigInt(B.e-e)); let P=p,Q=1n; if(e>=0)P=p<<BigInt(e); else Q=1n<<BigInt(-e); if(P===0n){ return (mode===1 && !(Object.is(a,-0)&&Object.is(b,-0)) && a!==0)? -0 : (a+b); } return roundRat(P,Q,mode); },
 subR(a,b,mode){ return exactFP.addR(a,-b,mode); },
 mulR(a,b,mode){ if(!fin(a)||!fin(b)) return a*b; if(a===0||b===0) return a*b; const A=dec(a),B=dec(b); const p=A.m*B.m, ee=A.e+B.e; let P=p,Q=1n; if(ee>=0)P=p<<BigInt(ee); else Q=1n<<BigInt(-ee); return roundRat(P,Q,mode); },
 divR(a,b,mode){ if(!fin(a)||!fin(b)||b===0||a===0) return a/b; const A=dec(a),B=dec(b); let P=A.m,Q=B.m; const ee=A.e-B.e; if(ee>=0)P<<=BigInt(ee); else Q<<=BigInt(-ee); if(Q<0n){P=-P;Q=-Q;} return roundRat(P,Q,mode); },
 sqrtR(a,mode){ if(!fin(a)||a<=0) return Math.sqrt(a); const s=Math.sqrt(a); const S=dec(s), X=dec(a); // compare s^2 vs a
   let L=S.m*S.m, le=2*S.e; let R=X.m, re=X.e; const sh=le-re; if(sh>=0) L<<=BigInt(sh); else R<<=BigInt(-sh);
   const c = R>L?1:R<L?-1:0; // a > s^2 => true sqrt > s
   if(mode===0||c===0) return s;
   const f2=new Float64Array(1),u2=new BigUint64Array(f2.buffer); const up=()=>{f2[0]=s;u2[0]+=1n;return f2[0];}, dn=()=>{f2[0]=s;u2[0]-=1n;return f2[0];};
   if(c>0) return mode===2? up(): s; else return (mode===1||mode===3)? dn(): s; }
};
