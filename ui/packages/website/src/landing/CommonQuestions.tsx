import { faq } from "./faq";

export function CommonQuestions() {
  return (
    <section id="pricing" className="questions" aria-labelledby="workspace-questions">
      <h2 className="sr-only" id="workspace-questions">Frequently asked questions</h2>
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
