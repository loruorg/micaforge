import type { CollectionEntry } from "astro:content";

export type UseCase = CollectionEntry<"useCases">;
export const USE_CASES_HREF = "/use-cases/";
export const useCaseHref = (id: string): string => `${USE_CASES_HREF}${id}/`;
export const inOrder = (entries: UseCase[]): UseCase[] => [...entries].sort((a, b) => a.data.order - b.data.order);
