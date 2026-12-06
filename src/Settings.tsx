import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SettingsView } from "./types";

/** Who writes Briefings, in a sentence for the top of the screen. */
export function settingsStatus(settings: SettingsView): string {
  if (settings.model_override) return `Briefings are written by ${settings.model_override} on this computer.`;
  if (settings.writer === "local") return `Briefings are written by ${settings.local_model} on this computer.`;
  const model = settings.paid_models.find((candidate) => candidate.id === settings.paid_model);
  return `Briefings are written by ${model?.name ?? settings.paid_model} over Anthropic's API.`;
}

/** Settings: which writer writes Briefings, and which model each writer uses. */
export function Settings({ settings, onChanged }: { settings: SettingsView; onChanged: () => void }) {
  const [key, setKey] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => setProblem(null), [settings]);

  const run = useCallback(
    (work: Promise<unknown>) => {
      setBusy(true);
      setProblem(null);
      work
        .then(onChanged)
        .catch((error) => setProblem(String(error)))
        .finally(() => setBusy(false));
    },
    [onChanged],
  );

  const choose = (to: Partial<Pick<SettingsView, "writer" | "local_model" | "paid_model">>) =>
    run(
      invoke("choose_writer", {
        writer: to.writer ?? settings.writer,
        localModel: to.local_model ?? settings.local_model,
        paidModel: to.paid_model ?? settings.paid_model,
      }),
    );

  const keepKey = () =>
    run(
      invoke("keep_paid_key", { key }).then(() => {
        setKey("");
      }),
    );

  const installed = settings.local_models ?? [];
  const has = installed.some((model) => model.name === settings.local_model);
  const localModels = has ? installed : [{ name: settings.local_model, gigabytes: 0 }, ...installed];

  return (
    <div className="settings">
      <section>
        <h2>Briefing writer</h2>
        <p className="note">
          A Briefing is written when a Story is opened. Choose what writes it. Briefings already written stay as they
          are until rewritten.
        </p>
        {settings.model_override && (
          <p className="note">
            Bloodhound was started with BLOODHOUND_BRIEFING_MODEL set to {settings.model_override}. That model writes
            every Briefing until the app is started without it, whatever is chosen here.
          </p>
        )}

        <div className="choice">
          <label className="pick">
            <input
              type="radio"
              name="writer"
              checked={settings.writer === "local"}
              disabled={busy}
              onChange={() => choose({ writer: "local" })}
            />
            <span>On this computer</span>
          </label>
          <p>
            A model run by Ollama. Nothing leaves this computer and nothing is charged. A Briefing takes a few minutes.
          </p>
          <label className="field">
            <span>Model</span>
            <select
              value={settings.local_model}
              disabled={busy || settings.local_models === null}
              onChange={(event) => choose({ local_model: event.target.value })}
            >
              {localModels.map((model) => (
                <option key={model.name} value={model.name}>
                  {model.gigabytes > 0
                    ? `${model.name} (${model.gigabytes.toFixed(1)} GB)`
                    : settings.local_models === null
                      ? model.name
                      : `${model.name} (not installed)`}
                </option>
              ))}
            </select>
          </label>
          {settings.local_models === null && (
            <p className="warning">Ollama is not running, so its models cannot be listed. Start Ollama to choose one.</p>
          )}
          {settings.local_models !== null && (
            <p className="hint">
              A larger model writes a fuller Briefing, but holds about its size in memory while it writes. One over
              half this computer's memory slows everything else down.
            </p>
          )}
          {settings.local_models !== null && !has && (
            <p className="warning">
              Ollama does not have {settings.local_model}. Run “ollama pull {settings.local_model}” in a terminal, or
              choose a model it has.
            </p>
          )}
        </div>

        <div className="choice">
          <label className="pick">
            <input
              type="radio"
              name="writer"
              checked={settings.writer === "paid"}
              disabled={busy || !settings.paid_key_kept}
              onChange={() => choose({ writer: "paid" })}
            />
            <span>Anthropic's API, paid</span>
          </label>
          <p>
            A stronger model, and faster. The text of the Articles a Briefing is written from
            is sent to Anthropic, and each Briefing is charged to your Anthropic account.
          </p>
          <label className="field">
            <span>Model</span>
            <select
              value={settings.paid_model}
              disabled={busy}
              onChange={(event) => choose({ paid_model: event.target.value })}
            >
              {settings.paid_models.map((model) => (
                <option key={model.id} value={model.id}>
                  {model.name}
                </option>
              ))}
            </select>
          </label>
          {settings.paid_key_kept ? (
            <div className="field">
              <span>API key</span>
              <span className="kept">Kept in this computer's keychain.</span>
              <button type="button" className="quiet" disabled={busy} onClick={() => run(invoke("forget_paid_key"))}>
                Forget key
              </button>
            </div>
          ) : (
            <form
              className="field"
              onSubmit={(event) => {
                event.preventDefault();
                keepKey();
              }}
            >
              <label htmlFor="paid-key">API key</label>
              <input
                id="paid-key"
                type="password"
                autoComplete="off"
                spellCheck={false}
                placeholder="From your Anthropic account"
                value={key}
                onChange={(event) => setKey(event.target.value)}
              />
              <button type="submit" className="quiet" disabled={busy || key.trim() === ""}>
                Keep key
              </button>
            </form>
          )}
          {!settings.paid_key_kept && (
            <p className="hint">
              The key is kept in this computer's keychain, not in Bloodhound's files. This writer can be chosen once a
              key is kept.
            </p>
          )}
        </div>

        {problem && (
          <p className="warning" role="alert">
            Could not change the setting. {problem}
          </p>
        )}
      </section>
    </div>
  );
}
