// An illustrated view of welcome.traqula, not a second query engine.
// Browser checks compare these four cuts with the actual WASM resolver.
const moments = [
  {
    time: "09:00",
    states: ["effective", "future", "future", "future"],
    arrival: "feed",
    summary:
      "The feed supports “high risk” at 88%. The analyst’s assertions are after this cut.",
  },
  {
    time: "09:05",
    states: ["effective", "effective", "future", "future"],
    arrival: "support",
    summary:
      "Two sources disagree. The analyst supports “low risk” at 95%; the feed’s 88% assertion remains in effect.",
  },
  {
    time: "09:30",
    states: ["effective", "history", "withdrawal", "future"],
    arrival: "withdrawal",
    summary:
      "The analyst withdraws their support for “low risk”. The 95% assertion stays in history. Only the feed’s evidence is in effect.",
  },
  {
    time: "09:31",
    states: ["effective", "history", "withdrawal", "effective"],
    arrival: "review",
    summary:
      "The analyst supports a separate “needs review” posit at 96%. The “low risk” posit and both assertions about it remain stored.",
  },
];

const labels = {
  effective: "In effect",
  future: "After cut",
  history: "History · withdrawn",
  withdrawal: "Support withdrawn",
};

export function initEvidenceTimeline() {
  const story = document.getElementById("evidence-story");
  const slider = document.getElementById("evidence-time");
  const play = document.getElementById("evidence-play");
  const buttons = [...story.querySelectorAll("[data-evidence-moment]")];
  const assertions = [...story.querySelectorAll("[data-assertion]")];
  const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
  const pulses = new Map();
  let index = Number(slider.value);
  let timer = null;

  function pause() {
    clearInterval(timer);
    timer = null;
    play.setAttribute("aria-pressed", "false");
    play.querySelector("span").textContent = "Play changes";
  }

  function render(next, animate = true) {
    index = next;
    const moment = moments[index];
    const effectiveCount = moment.states.filter(
      (state) => state === "effective",
    ).length;
    slider.value = String(index);
    slider.style.setProperty(
      "--evidence-progress",
      `${(index / (moments.length - 1)) * 100}%`,
    );
    slider.setAttribute(
      "aria-valuetext",
      `${moment.time} UTC. ${moment.summary}`,
    );
    document.getElementById("evidence-cut").textContent = `${moment.time} UTC`;
    document.getElementById("evidence-count").textContent =
      `${effectiveCount} effective ${effectiveCount === 1 ? "assertion" : "assertions"}`;
    document.getElementById("evidence-summary").textContent = moment.summary;
    assertions.forEach((assertion, i) => {
      assertion.dataset.state = moment.states[i];
      assertion.querySelector(".assertion-state").textContent =
        labels[moment.states[i]];
      pulses.get(assertion)?.cancel();
      if (
        animate &&
        !reducedMotion.matches &&
        assertion.dataset.assertion === moment.arrival
      ) {
        pulses.set(
          assertion,
          assertion.animate(
            [
              {
                outlineColor:
                  moment.states[i] === "withdrawal" ? "#edc792" : "#d3f593",
                outlineOffset: "1px",
              },
              { outlineColor: "transparent", outlineOffset: "6px" },
            ],
            { duration: 750, easing: "ease-out" },
          ),
        );
      }
    });
    buttons.forEach((button, i) =>
      button.setAttribute("aria-pressed", String(i === index)),
    );
  }

  buttons.forEach((button, i) =>
    button.addEventListener("click", () => {
      pause();
      render(i);
    }),
  );
  slider.addEventListener("input", () => {
    pause();
    render(Number(slider.value));
  });
  play.addEventListener("click", () => {
    if (timer !== null) {
      pause();
      return;
    }
    render(0);
    play.setAttribute("aria-pressed", "true");
    play.querySelector("span").textContent = "Pause";
    timer = setInterval(() => {
      render(index + 1);
      if (index === moments.length - 1) pause();
    }, 2600);
  });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) pause();
  });
  window.addEventListener("pagehide", pause);
  reducedMotion.addEventListener("change", () => {
    if (reducedMotion.matches)
      pulses.forEach((animation) => animation.cancel());
  });
  render(index, false);
}
