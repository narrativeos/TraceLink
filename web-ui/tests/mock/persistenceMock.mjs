export const isTauri = true;
export const checkpointStore = new Map();
export const db = {
  saveCheckpoint: async (threadId, ns, json) => { checkpointStore.set(threadId + '|' + ns, json); },
  listOntologyConcepts: async () => [],
  listOntologyProperties: async () => [],
  getItemOntology: async () => [],
  getReportOntology: async () => [],
  getStandardChapters: async () => [],
  getClauseOntology: async () => [],
  getClauseRelations: async () => [],
  getStandardOntology: async () => [],
  listStandardDomains: async () => [],
  listDomains: async () => []
};