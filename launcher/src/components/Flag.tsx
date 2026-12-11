// Language flags: small inline SVGs in a rounded 3:2 tile, never emoji (Windows does not draw flag emoji). The same
// drawings are in website/templates/_flags.html.

const FLAGS: Record<string, string> = {
  us: '<rect width="30" height="20" fill="#b22234"/><path fill="#fff" d="M0 1.54h30v1.54H0zM0 4.62h30v1.54H0zM0 7.69h30v1.54H0zM0 10.77h30v1.54H0zM0 13.85h30v1.54H0zM0 16.92h30v1.54H0z"/><rect width="12" height="10.77" fill="#3c3b6e"/><g fill="#fff"><circle cx="2.2" cy="2.2" r=".6"/><circle cx="4.7" cy="2.2" r=".6"/><circle cx="7.2" cy="2.2" r=".6"/><circle cx="9.7" cy="2.2" r=".6"/><circle cx="3.45" cy="5.4" r=".6"/><circle cx="5.95" cy="5.4" r=".6"/><circle cx="8.45" cy="5.4" r=".6"/><circle cx="2.2" cy="8.6" r=".6"/><circle cx="4.7" cy="8.6" r=".6"/><circle cx="7.2" cy="8.6" r=".6"/><circle cx="9.7" cy="8.6" r=".6"/></g>',
  es: '<rect width="30" height="20" fill="#aa151b"/><rect y="5" width="30" height="10" fill="#f1bf00"/>',
  br: '<rect width="30" height="20" fill="#009b3a"/><path d="M15 2.6 27.4 10 15 17.4 2.6 10Z" fill="#fedf00"/><circle cx="15" cy="10" r="4.3" fill="#002776"/><path d="M10.9 9.1c2.8-.5 5.9.1 8.3 1.9" fill="none" stroke="#fff" stroke-width=".7"/>',
  ru: '<rect width="30" height="20" fill="#fff"/><rect y="6.67" width="30" height="6.67" fill="#0039a6"/><rect y="13.33" width="30" height="6.67" fill="#d52b1e"/>',
  cn: '<rect width="30" height="20" fill="#de2910"/><g fill="#ffde00"><polygon points="5.00,2.00 5.67,4.07 7.85,4.07 6.09,5.35 6.76,7.43 5.00,6.15 3.24,7.43 3.91,5.35 2.15,4.07 4.33,4.07"/><polygon points="9.14,2.51 9.62,1.97 9.25,1.34 9.91,1.63 10.39,1.08 10.33,1.80 11.00,2.09 10.29,2.25 10.22,2.97 9.85,2.35"/><polygon points="11.01,4.14 11.66,3.82 11.56,3.10 12.07,3.62 12.72,3.30 12.38,3.95 12.88,4.47 12.17,4.34 11.83,4.99 11.73,4.27"/><polygon points="11.04,6.73 11.76,6.70 11.96,6.00 12.21,6.68 12.94,6.66 12.37,7.10 12.62,7.79 12.01,7.38 11.44,7.83 11.64,7.13"/><polygon points="9.22,8.38 9.90,8.63 10.35,8.06 10.32,8.79 11.00,9.05 10.30,9.24 10.26,9.96 9.87,9.36 9.16,9.55 9.62,8.98"/></g>',
  de: '<rect width="30" height="20" fill="#000"/><rect y="6.67" width="30" height="6.67" fill="#dd0000"/><rect y="13.33" width="30" height="6.67" fill="#ffce00"/>',
};

export function Flag({ code, width = 20, className }: { code: string; width?: number; className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={`inline-flex shrink-0 overflow-hidden rounded-[3px] leading-none shadow-[0_0_0_1px_rgb(255_240_210/0.14)] ${className ?? ""}`}
      style={{ width }}
    >
      <svg viewBox="0 0 30 20" width={width} height={Math.round((width * 2) / 3)} className="block" dangerouslySetInnerHTML={{ __html: FLAGS[code] ?? FLAGS.us }} />
    </span>
  );
}
