import { faq } from "./faq";

export function CommonQuestions() {
  return (
    <section id="pricing" className="questions" aria-label="Workspace questions">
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
