const shapes={
  home:"M12 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-7 M10 14l.5-3L19 2.5a1 1 0 0 1 1.5 0l1 1a1 1 0 0 1 0 1.5L13 13.5 10 14Z",
  search:"M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0Zm-1.8 4.7L21 21",
  projects:"M3 7V5q0-1 1-1h6l2 2h8q1 0 1 1v11q0 2-2 2H5q-2 0-2-2Zm0 2h18",
  skills:"M10 7a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0Zm11 0a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0ZM10 17a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0Zm11 0a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0Z",
  timers:"M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 6v6l4 2",
  down:"m6 9 6 6 6-6",right:"m9 5 7 7-7 7",left:"m15 5-7 7 7 7",
  plus:"M12 4v16m-8-8h16",send:"M12 20V4m-7 7 7-7 7 7",close:"M6 6l12 12M18 6 6 18",
  sidebar:"M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2Zm4 0v16",
  settings:"m9.5 4 1-2h3l1 2 2 1 2.3-.2 1.8 2.9-1 2.1v4.4l1 2.1-1.8 2.9-2.3-.2-2 1-1 2h-3l-1-2-2-1-2.3.2-1.8-2.9 1-2.1V9.8l-1-2.1 1.8-2.9L7.5 5ZM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0Z",
  arrow:"M4 12h16m-7-7 7 7-7 7",history:"M3 4v5h5M3.5 8A9 9 0 1 1 3 15M12 7v5l3 2",
  check:"m5 12 4 4L19 6",file:"M14 3H5v18h14V8Zm0 0v6h5m-11 4h8m-8 4h5",
  model:"M11 4q0 7-8 8 8 1 8 8 1-7 8-8-7-1-8-8Zm8-2v5m-2.5-2.5h5",
  user:"M16 8a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM4 21a8 6 0 0 1 16 0",
  example:"M4 4h6v6H4Zm10 0h6v6h-6ZM4 14h6v6H4Zm13 0v6m-3-3h6",
  refresh:"M20 4v6h-6M20 10A8 8 0 1 0 19 17",
  back:"M20 12H4m7-7-7 7 7 7",swap:"M3 7h17l-4-4M21 17H4l4 4", info:"M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 11v5m0-9v.5",
};
export type IconName=keyof typeof shapes;
export function Icon({name,size=18}:{name:IconName;size?:number}){
 return <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round"><path d={shapes[name]}/></svg>;
}
export function BrandMark(){
 return <svg width="32" height="26" viewBox="0 0 35 27" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M2 20.6 15.3 5.1l4.3 4.8M8.6 20.6 22.8 7l4.5 5M14.6 20.6l14.8-7.2 3.2 4.1-10.4 3.1H2"/></svg>;
}
