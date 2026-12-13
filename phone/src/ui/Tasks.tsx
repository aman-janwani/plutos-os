import { useEffect, useRef, useState } from "preact/hooks";
import { IconCheck, IconSend, IconStop } from "./icons";
import { useAppState, useStore } from "./hooks";
import type { Task } from "../state/app";

const IDEAS = ["Make my timetable", "Tidy my Downloads folder", "Find last week's notes"];

function TaskBlock({ task, last }: { task: Task; last: boolean }) {
  const { actions } = useStore();
  const working = task.status === "working";
  return (
    <article class="task" aria-label={task.text}>
      {task.mode !== "computer" && <p class="me">{task.text}</p>}
      {task.mode === "computer" && <p class="from-computer">{task.text}</p>}
      <div class={`reply reply-${task.status}`}>
        {task.steps.length > 0 && (
          <ol class="steps">
            {task.steps.map((s, i) => {
              const current = working && !s.done && i === task.steps.length - 1;
              return (
                <li key={s.n} class={s.done ? "is-done" : current ? "is-now" : ""}>
                  <span class="step-dot" aria-hidden="true">{s.done ? <IconCheck /> : null}</span>
                  <span class="step-text">
                    {s.text}
                    <span class="sr-only">{s.done ? " (done)" : current ? " (now)" : ""}</span>
                  </span>
                </li>
              );
            })}
          </ol>
        )}
        {working && task.steps.length === 0 && (
          <p class="thinking" role="status">
            <span class="dotdot" aria-hidden="true" />
            Working on it
          </p>
        )}
        {task.result && <p class={`result${task.status === "failed" ? " is-bad" : ""}`}>{task.result}</p>}
        {task.status === "done" && !task.result && <p class="result">Done.</p>}
        {working && last && (
          <button class="btn btn-small btn-quiet" type="button" onClick={() => void actions.stopTask()}>
            <IconStop /> Stop
          </button>
        )}
      </div>
    </article>
  );
}

export function Tasks() {
  const s = useAppState();
  const { actions } = useStore();
  const [text, setText] = useState("");
  const [screen, setScreen] = useState(false);
  const end = useRef<HTMLDivElement>(null);
  const can = s.level === "view_and_approve";
  const live = s.conn === "live";
  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [s.tasks]);
  const send = () => {
    if (!text.trim() || !can || !live) return;
    void actions.sendTask(text, screen ? "do" : "ask");
    setText("");
  };
  return (
    <section class="tasks" aria-label="Tasks">
      <div class="thread">
        {s.tasks.length === 0 ? (
          <div class="empty">
            <h2 class="empty-title">What should Plutos do?</h2>
            <p>Type a task. You'll see each step as it happens.</p>
            {can && (
              <div class="ideas">
                {IDEAS.map((i) => (
                  <button key={i} class="chip" type="button" onClick={() => setText(i)}>
                    {i}
                  </button>
                ))}
              </div>
            )}
          </div>
        ) : (
          s.tasks.map((t, i) => <TaskBlock key={t.id} task={t} last={i === s.tasks.length - 1} />)
        )}
        <div ref={end} />
      </div>
      {can ? (
        <form
          class="composer"
          onSubmit={(e) => {
            e.preventDefault();
            send();
          }}
        >
          <label class="sr-only" for="task-text">
            Task
          </label>
          <textarea
            id="task-text"
            class="composer-text"
            rows={1}
            value={text}
            placeholder={live ? "Ask Plutos to do something" : "Waiting for your computer…"}
            onInput={(e) => setText((e.target as HTMLTextAreaElement).value)}
            maxLength={4000}
            enterkeyhint="send"
          />
          <div class="composer-row">
            <button class={`toggle${screen ? " is-on" : ""}`} type="button" role="switch" aria-checked={screen} onClick={() => setScreen(!screen)}>
              <span class="toggle-knob" aria-hidden="true" />
              Use the screen
            </button>
            <button class="send" type="submit" aria-label="Send task" disabled={!text.trim() || !live}>
              <IconSend />
            </button>
          </div>
        </form>
      ) : (
        <p class="composer-off">This phone can look but not send tasks. You can change that in Plutos settings.</p>
      )}
    </section>
  );
}
