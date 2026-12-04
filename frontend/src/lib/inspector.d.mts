export function carTitle(facts: { number?: string | null; vehicle?: string | null; plate?: string | null }, file: string): string;
export function carDetail(facts: { team?: string | null; colour?: string | null; plate?: string | null; vehicle?: string | null }): string;
export function positionLine(at: { index: number; size: number; burst: number; bursts: number }): string;
export function shotLines(frame: object | null | undefined): { camera: string; settings: string; taken: string };
export function starSource(frame: { manual_stars?: number | null } | null | undefined): string;
