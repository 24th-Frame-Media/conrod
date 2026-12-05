/* Fast keyboard culling: one serial engine queue and one press against the model. Pure, so node --test can drive it. */

/**
 * Writes decisions one at a time, in the order they were made, without ever awaiting inside the key handler.
 * A press that lands while an earlier save is in flight waits in `tail`; it is neither dropped nor applied to
 * the frame that was already decided.
 */
export function createCullQueue({ save, onError }) {
  let tail = Promise.resolve();
  let pending = 0;
  const enqueue = (id, values) => {
    pending += 1;
    const run = async () => {
      try { await save(id, values); }
      catch (error) { onError?.(error); }
      finally { pending -= 1; }
    };
    tail = tail.then(run, run);
    return tail;
  };
  return { enqueue, drain: () => tail, get pending() { return pending; } };
}

/**
 * Resolve one press against the cursor that is current at this instant, never against the render it was
 * mounted with. `apply` changes the model, `next` moves the cursor; the returned id is the frame that was
 * decided, so a slow render can neither swallow the press nor replay it onto the same frame.
 */
export function pressFrame({ at, values, apply, next }) {
  if (at == null) return null;
  apply?.(at, values);
  return { id: at, next: next?.(at, values) ?? null };
}
