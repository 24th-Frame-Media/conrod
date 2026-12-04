export function burstWindow(count: number, index: number, before?: number, after?: number): { from: number; to: number };
export function burstHead(at: { burst: number; frames: number; keepers: number }): string;
export function scrollToShow(left: number, width: number, viewLeft: number, viewWidth: number, margin?: number): number | null;
