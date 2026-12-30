export function download(name:string,content:string|Uint8Array<ArrayBuffer>,mime="text/plain"){const a=document.createElement("a");a.href=URL.createObjectURL(new Blob([content],{type:mime}));a.download=name;a.click();URL.revokeObjectURL(a.href)}
export const CSV="text/csv;charset=utf-8",XLSX="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
/** The byte order mark lets Excel recognise UTF-8. */
export const BOM="\ufeff";
export const fileName=(name:string)=>name.replace(/[<>:"/\\|?*\u0000-\u001f]/g,"_");
