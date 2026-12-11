/** Names shown for machines. A host name is never written into the evidence file or the clip. */
export const MACHINE_LABELS = (machine) => {
  if (machine.includes('macbook')) return 'Mac';
  if (machine === 'omit') return 'Linux';
  throw new Error(`no label for machine ${machine}`);
};
