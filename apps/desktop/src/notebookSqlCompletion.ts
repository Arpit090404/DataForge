import { invoke } from '@tauri-apps/api/core';
import type { CompletionSource } from '@codemirror/autocomplete';
import {
  createSqlCompletionSource,
  type SqlCompletionCatalog,
  type SqlCompletionRelation,
  type SqlCompletionSchema,
} from './sqlCompletion';

// A slow CSV stays in flight for the next completion; available choices can render now.
const schemaWaitMs = 300;

function waitForMetadata(work: Promise<unknown>): Promise<void> {
  return new Promise(resolve => {
    const timeout = setTimeout(resolve, schemaWaitMs);
    const finish = () => {
      clearTimeout(timeout);
      resolve();
    };
    void work.then(finish, finish);
  });
}

export function createNotebookSqlCompletion(projectId: string) {
  let relations: readonly SqlCompletionRelation[] = [];
  let catalogRequest: Promise<void> | undefined;
  let catalogLoaded = false;
  const schemas = new Map<string, Promise<void>>();

  function prefetch() {
    catalogRequest ??= invoke<SqlCompletionCatalog>('sql_completion_catalog_v1', { projectId })
      .then(catalog => {
        if (catalog.project_id === projectId) relations = catalog.relations;
      })
      .catch(() => {})
      .finally(() => { catalogLoaded = true; });
    return catalogRequest;
  }

  function loadSchema(schemaKey: string) {
    let request = schemas.get(schemaKey);
    if (!request) {
      request = invoke<SqlCompletionSchema>('sql_completion_schema_v1', { projectId, schemaKey })
        .then(schema => {
          if (schema.project_id !== projectId || schema.schema_key !== schemaKey || !schema.columns) return;
          relations = relations.map(relation => relation.schema_key === schemaKey
            ? { ...relation, columns: schema.columns } : relation);
        })
        .catch(() => {});
      schemas.set(schemaKey, request);
    }
    return request;
  }

  const complete = createSqlCompletionSource(() => relations, (keys, signal) =>
    signal.aborted ? Promise.resolve() : waitForMetadata(Promise.all(keys.map(loadSchema))),
  );
  const source: CompletionSource = context => {
    if (catalogLoaded) return complete(context);

    // An initial catalog response describes only this document and cursor context.
    context.addEventListener('abort', () => {}, { onDocChange: true });
    return waitForMetadata(prefetch()).then(() => context.aborted ? null : complete(context));
  };
  return { prefetch, source };
}
