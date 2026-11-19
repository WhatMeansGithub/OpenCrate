// Extra sections other features add to the Edit info dialog (e.g. the Tags row).
// Lives in core so the edit feature needn't import the features that add them.
import type { Component } from "svelte";

export interface EditSection {
  id: string;
  /** Rendered below the dialog's fields; changes it makes apply at once. */
  component: Component<{ trackIds: number[] }>;
}

const sections: EditSection[] = [];

export function addEditSection(section: EditSection) {
  if (!sections.some((s) => s.id === section.id)) sections.push(section);
}

export const editSections = (): EditSection[] => sections;
