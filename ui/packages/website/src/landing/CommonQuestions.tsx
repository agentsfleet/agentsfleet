import { DisplayLG } from "@agentsfleet/design-system";
import { faq } from "./faq";

export function CommonQuestions() {
  return (
    <section id="pricing" className="questions" aria-labelledby="workspace-questions">
      <DisplayLG className="wrap" id="workspace-questions">Frequently asked questions</DisplayLG>
      <div className="wrap question-list">
        {faq.map(({ id, question, answer }) => (
          <details key={id} id={id}>
            <summary>{question}</summary>
            <p>{answer}</p>
          </details>
        ))}
      </div>
    </section>
  );
}
