import type { ComponentProps } from "react";
import {InputCard} from "../components/InputCard";
import {Icon} from "../components/Icon";
import type {Header} from "../lib/trial";

export function PaperWaves(){
  const folds=[
    ["M122 296C371 271 318 56 568 10Q730 -24 960 24L960 432H122Z","#e1e7f5"],
    ["M128 297C427 230 526 -6 960 108L960 450H128Z","#c9d4e9"],
    ["M238 380C441 341 545 45 960 113L960 440H238Z","#bbc9e1"],
    ["M234 381C474 328 623 121 960 137L960 450H234Z","#c3cee3"],
    ["M394 374C613 348 699 170 960 158L960 450H394Z","#c9d3e6"],
    ["M436 374C653 350 817 221 960 203L960 450H436Z","#c1cce0"],
  ];
  return <svg className="paper-waves" viewBox="0 0 960 460" preserveAspectRatio="none" aria-hidden="true">
    <defs>
      <linearGradient id="fade-paper" x1="0" y1=".6" x2="1" y2=".35"><stop stopColor="white" stopOpacity="0"/><stop offset=".46" stopColor="white" stopOpacity=".86"/><stop offset="1" stopColor="white"/></linearGradient>
      <mask id="soft-folds"><rect width="960" height="460" fill="url(#fade-paper)"/></mask>
      {folds.map(([,color],i)=><linearGradient key={i} gradientUnits="userSpaceOnUse" id={"sheet-"+i} x1={658+i*31} y1={i===0?14:51+(i-1)*29} x2={700+i*32} y2={i===0?188:163+(i-1)*47}>
         <stop stopColor={color}/><stop offset=".65" stopColor="#e6ebf6"/><stop offset="1" stopColor="#f6f7fc"/>
      </linearGradient>)}
    </defs>
    <g mask="url(#soft-folds)">{folds.map(([path],i)=><path key={i} d={path} fill={"url(#sheet-"+i+")"} stroke="#fff" strokeOpacity=".47" strokeWidth=".9"/>)}</g>
  </svg>;
}

type Props=ComponentProps<typeof InputCard>&{recent?:Header;onOpen:(id:string)=>void;message:string};
export default function HomeView({recent,onOpen,message,...input}:Props){
 return <section className="home-stage">
   <div className="home-content">
     <h1>有什么工作，交给我。</h1>
     <InputCard {...input}/>
     {message&&<p className="alert-box form-error" role="alert" data-testid="task-error">{message}</p>}
     {recent&&<button className="resume" onClick={()=>onOpen(recent.id)}><Icon name="history" size={16}/><span>继续{recent.title}</span><Icon name="arrow" size={16}/></button>}
   </div>
 </section>;
}
