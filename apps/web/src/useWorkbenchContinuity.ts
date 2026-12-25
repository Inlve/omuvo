import { useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ConnectionState, RuntimeClient } from '@omuvo/client';
import type { WorkbenchResult, WorkbenchState } from '@omuvo/protocol/v1';
import {
  reconcileSave,
  savedStateKey,
  withSavedDrafts,
  workbenchCapacityIssue,
  type Preferences,
} from './workbenchPreferences';

function allowsContinuity(connection: ConnectionState) {
  return (
    connection.status === 'ready' &&
    connection.capabilities.includes('Workbench.read') &&
    connection.capabilities.includes('Workbench.save')
  );
}

export function useWorkbenchContinuity(
  client: RuntimeClient,
  connection: ConnectionState,
  preferences: Preferences,
  apply: (state: WorkbenchState, initial: boolean) => void,
  canApply: (state: WorkbenchState) => boolean,
) {
  const available = allowsContinuity(connection);
  const current = useRef({ preferences, apply, canApply });
  const initialPreferences = useRef(preferences);
  const generation = useRef(0);
  const attempted = useRef(-1);
  const authority = useRef<WorkbenchResult | undefined>(undefined);
  const uncertain = useRef<WorkbenchResult | undefined>(undefined);
  const running = useRef(false);
  const [epoch, setEpoch] = useState(0);
  const [checked, setChecked] = useState(-1);
  const [record, setRecord] = useState<WorkbenchResult>();
  const [conflict, setConflict] = useState<WorkbenchResult>();
  const [issue, setIssue] = useState<'read' | 'write' | 'uncertain'>();
  const [busy, setBusy] = useState(false);
  const ready = available && checked === epoch && Boolean(conflict ?? record);
  const preferencesKey = useMemo(() => savedStateKey(preferences), [preferences]);
  const target = conflict ?? record;
  const targetDrafts = target?.state?.drafts;
  const capacityIssue = useMemo(
    () => workbenchCapacityIssue(withSavedDrafts(preferences, targetDrafts)),
    [preferences, targetDrafts],
  );

  useLayoutEffect(() => {
    current.current = { preferences, apply, canApply };
  }, [preferences, apply, canApply]);

  useEffect(() => {
    let served = allowsContinuity(client.state);
    return client.watchState((next) => {
      const available = allowsContinuity(next);
      if (served !== available) setEpoch(++generation.current);
      served = available;
    });
  }, [client]);

  function adopt(
    observed: WorkbenchResult,
    applyPreferences: boolean,
    initial = !authority.current,
  ) {
    authority.current = observed;
    setRecord(observed);
    setConflict(undefined);
    setIssue(undefined);
    if (applyPreferences && observed.state) current.current.apply(observed.state, initial);
  }

  function synchronize(observed: WorkbenchResult) {
    const unconfirmed = uncertain.current;
    if (unconfirmed) {
      uncertain.current = undefined;
      const outcome = reconcileSave(observed, unconfirmed);
      if (outcome === 'observed') {
        adopt(observed, false);
        return;
      }
      if (outcome === 'unchanged') {
        setIssue('write');
        return;
      }
      setIssue(undefined);
      setConflict(observed);
      return;
    }
    const known = authority.current;
    if (known?.revision === observed.revision) {
      setIssue((previous) => (previous === 'read' ? undefined : previous));
      return;
    }
    const baseline = known?.state
      ? withSavedDrafts(current.current.preferences, known.state.drafts)
      : { ...current.current.preferences, lastSessionId: initialPreferences.current.lastSessionId };
    const localChanged =
      savedStateKey(baseline) !== savedStateKey(known?.state ?? initialPreferences.current);
    if (observed.state && (localChanged || !current.current.canApply(observed.state))) {
      setIssue(undefined);
      setConflict(observed);
    } else {
      adopt(observed, true);
    }
  }

  function start() {
    running.current = true;
    setBusy(true);
  }

  function finish() {
    running.current = false;
    setBusy(false);
  }

  async function refresh() {
    if (running.current || !allowsContinuity(client.state)) return;
    const requestEpoch = generation.current;
    attempted.current = requestEpoch;
    start();
    try {
      const observed = await client.readWorkbench();
      if (requestEpoch === generation.current) {
        synchronize(observed);
        setChecked(requestEpoch);
      }
    } catch {
      if (requestEpoch === generation.current && !uncertain.current) setIssue('read');
    } finally {
      finish();
    }
  }

  async function write(state: WorkbenchState | undefined, base = authority.current) {
    if (
      !base ||
      running.current ||
      uncertain.current ||
      workbenchCapacityIssue(state) ||
      !allowsContinuity(client.state) ||
      generation.current !== checked
    )
      return;
    const requestEpoch = generation.current;
    start();
    try {
      const observed = await client.saveWorkbench({ expectedRevision: base.revision, state });
      if (requestEpoch === generation.current) adopt(observed, false);
      else uncertain.current = { revision: base.revision, state };
    } catch {
      uncertain.current = { revision: base.revision, state };
      setIssue('uncertain');
      if (requestEpoch === generation.current && allowsContinuity(client.state)) {
        try {
          const observed = await client.readWorkbench();
          if (requestEpoch === generation.current) synchronize(observed);
        } catch {
          setIssue('uncertain');
        }
      }
    } finally {
      finish();
    }
  }

  const refreshOnWake = useEffectEvent(() => void refresh());

  useEffect(() => {
    if (available && !busy && attempted.current !== epoch) refreshOnWake();
  }, [available, busy, epoch]);

  useEffect(() => {
    const onFocus = () => refreshOnWake();
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [client]);

  const savePreferences = useEffectEvent(() => {
    if (!ready || busy || issue || conflict || capacityIssue || !record?.state) return;
    const state = withSavedDrafts(current.current.preferences, record.state.drafts);
    if (savedStateKey(state) !== savedStateKey(record.state)) void write(state, record);
  });

  useEffect(() => {
    if (!ready || busy || issue || conflict || capacityIssue || !record?.state) return;
    const timer = window.setTimeout(savePreferences, 650);
    return () => window.clearTimeout(timer);
  }, [ready, busy, issue, conflict, capacityIssue, record, preferencesKey]);

  const editable = ready && !busy && !conflict && issue !== 'uncertain' && issue !== 'read';
  const clearBase = target;
  const clearRevision =
    ready && !busy && issue !== 'uncertain' && issue !== 'read' && clearBase?.state
      ? clearBase.revision
      : undefined;
  return {
    available,
    ready,
    editable,
    busy,
    record,
    conflict,
    issue,
    capacityIssue,
    refresh,
    clearRevision,
    clear: (revision: string) => {
      if (clearRevision === revision) void write(undefined, clearBase);
    },
    setState: (state?: WorkbenchState) => {
      if (editable) void write(state);
    },
    useRuntimeState: () => {
      if (
        conflict &&
        !busy &&
        available &&
        checked === epoch &&
        (!conflict.state || current.current.canApply(conflict.state))
      )
        adopt(conflict, true, false);
    },
    saveLocalPreferences: () => {
      const base = conflict ?? record;
      if (base?.state && issue !== 'read')
        void write(withSavedDrafts(preferences, base.state.drafts), base);
    },
  };
}
