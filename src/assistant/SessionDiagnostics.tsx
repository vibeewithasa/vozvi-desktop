import { useLocale } from "../i18n";
import { usePrivacy } from "../privacy/privacy";
import { PromptPreview } from "./Answer";
import { intentDecisionLabels, intentKindLabels, intentReasonLabels, type Settings, type Snapshot } from "./assistant";

/**
 * What the running session is doing under the surface: how each thing heard was classified and the exact
 * prompt that would be built. Technical, so it lives with the diagnostics rather than in the session itself.
 */
export function SessionDiagnostics({ snapshot, settings, live }: { snapshot: Snapshot | null; settings: Settings | null; live: boolean }) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const sessionId = snapshot?.transcript.sessionId ?? null;
  const segment = snapshot?.segment ?? null;
  const heard = snapshot?.transcript.segments ?? [];
  if (privacy.hidden || sessionId === null || (!heard.length && segment === null)) return null;
  const newest = heard[heard.length - 1];
  return (
    <>
      {heard.length > 0 && (
        <details className="advanced">
          <summary>{t("intentAdvanced")}</summary>
          <ol className="intent-log">
            {[...heard].reverse().slice(0, 12).map((entry) => (
              <li key={entry.id} data-decision={entry.intent.decision}>
                <span className="intent-text">{entry.text}</span>
                <span className="intent-why">
                  {t(intentDecisionLabels[entry.intent.decision])} · {t(intentKindLabels[entry.intent.kind])} · {t(intentReasonLabels[entry.intent.reason])}
                </span>
              </li>
            ))}
          </ol>
        </details>
      )}
      {segment !== null && (
        <details className="advanced">
          <summary>{t("testAdvanced")}</summary>
          <PromptPreview key={JSON.stringify([sessionId, segment, newest?.id, newest?.text, snapshot?.memoryCount])}
            question={{ id: newest ? `${newest.id}` : "preview", text: newest?.text ?? "", sessionId, segment }}
            settings={settings} enabled={live && settings !== null} />
        </details>
      )}
    </>
  );
}
