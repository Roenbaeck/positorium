import { test, expect } from "@playwright/test";

async function run(page) {
  await page.locator("#run-query").click();
  await expect(page.locator("#run-query")).toBeEnabled();
  await expect(page.locator("#query-error")).toBeHidden();
}

test("all four examples return real evidence and a typed execution plan", async ({
  page,
  baseURL,
}) => {
  const errors = [];
  const external = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("request", (request) => {
    if (new URL(request.url()).origin !== new URL(baseURL).origin)
      external.push(request.url());
  });
  await page.goto("/");
  await run(page);
  await expect(page.locator("#table-result tbody tr")).toHaveCount(2);
  await expect(page.locator("#table-result th .column-type")).toHaveText([
    "string", "string", "certainty",
  ]);
  await expect(page.locator("#table-result .badge")).toHaveCount(0);
  await expect(page.locator("#table-result")).toContainText('"high risk"');
  await expect(page.locator("#table-result")).toContainText('"needs review"');
  await expect(page.locator("#table-result")).not.toContainText('"low risk"');
  await page.getByRole("button", { name: "JSON", exact: true }).click();
  const output = JSON.parse(await page.locator("#json-result").innerText());
  expect(output.interface_version).toBe("1");
  expect(output.traqula_version).toBe(1);
  expect(output.result_sets[0].rows).toHaveLength(2);
  expect(output.result_sets[0].rows[0][2]).toMatchObject({
    kind: "literal",
    family: "certainty",
  });
  await page.getByRole("button", { name: "Table", exact: true }).click();
  await page.locator("[data-example=rewind]").click();
  await run(page);
  await expect(page.locator("#table-result tbody tr")).toHaveCount(2);
  await expect(page.locator("#table-result")).toContainText('"low risk"');
  await expect(page.locator("#table-result")).toContainText("95%");
  await expect(page.locator("#table-result")).not.toContainText(
    '"needs review"',
  );
  await page.locator("[data-example=history]").click();
  await run(page);
  await expect(page.locator("#table-result tbody tr")).toHaveCount(4);
  await expect(page.locator("#table-result")).toContainText("0%");
  await expect(page.locator("#table-result")).toContainText(
    "2026-01-12 09:30:00",
  );
  await page.locator("[data-example=plan]").click();
  await run(page);
  const plan = JSON.parse(await page.locator(".plan-output").innerText());
  expect(plan).toHaveProperty("root");
  expect(plan).toHaveProperty("version", 2);
  expect(errors).toEqual([]);
  expect(external).toEqual([]);
});

for (const studio of [false, true]) {
  test(`${studio ? "Studio" : "playground"} labels only mixed columns per cell`, async ({
    page,
  }) => {
    await page.goto(studio ? "/studio.html" : "/");
    if (studio)
      await expect(page.locator("#statusBar")).toContainText("Quick example loaded");
    await page.locator(studio ? "#script" : "#query-editor").fill(`
      add role reading;
      add posit [{(+one, reading)}, 160, '2022'],
                [{(+two, reading)}, +001.00, '2023'],
                [{(+three, reading)}, 95%, '2024'],
                [{(+four, reading)}, '2024-05', '2025'];
      search [{(?item, reading)}, ?v, ?t] return ?item, ?v, ?t order by ?t;
      search [{(*, reading)}, ?v, ?t] where ?v === 160 return ?v, ?t;
    `);
    if (studio) {
      await page.locator("#runBtn").click();
      await expect(page.locator("#statusBar")).toContainText("Query complete");
    } else {
      await run(page);
    }

    const table = page.locator(studio ? "#resultsTable" : "#table-result");
    const headers = table.locator("th .column-type");
    await expect(headers).toHaveText([
      "thing", "certainty, decimal, integer, time literal", "time",
    ]);
    await expect(table.locator("td:nth-child(2) .badge")).toHaveText([
      "integer", "decimal", "certainty", "time literal",
    ]);
    await expect(table.locator(".badge")).toHaveCount(4);
    await expect(table.locator("tbody")).toContainText("+001.00");

    await page.locator(studio ? "#resultSetSelect" : "#result-set").selectOption("1");
    await expect(headers).toHaveText(["integer", "time"]);
    await expect(table.locator(".badge")).toHaveCount(0);
    await expect(table.locator("td")).toHaveText(["160", "2022"]);
  });
}

test("Studio updates earlier badges when a new type arrives in the selected stream", async ({
  page,
}) => {
  await page.goto("/studio.html");
  await expect(page.locator("#statusBar")).toContainText("Quick example loaded");
  // Hold a stream open so the selection can change between row events.
  await page.evaluate(() => {
    document.querySelector("#wasmMode").checked = false;
    document.querySelector("#streamMode").checked = true;
    const stream = new ReadableStream({
      start(controller) {
        window.sendEvents = (events) => {
          for (const event of events) {
            const data = `data: ${JSON.stringify(event)}\n\n`;
            controller.enqueue(new TextEncoder().encode(data));
          }
          if (!events.length) controller.close();
        };
      },
    });
    window.fetch = async () => new Response(stream);
  });
  const send = (...events) => page.evaluate((batch) => window.sendEvents(batch), events);
  await page.locator("#runBtn").click();
  await send(
    { event: "result_set_start", index: 0, columns: ["older"] },
    { event: "row", index: 0, row: [{ kind: "literal", text: "123" }] },
    { event: "result_set_end", index: 0, row_count: 1 },
    { event: "result_set_start", index: 1, columns: ["value"] },
  );
  const header = page.locator("#resultsTable .column-type");
  const badges = page.locator("#resultsTable .badge");
  await expect(header).toHaveText("literal");
  await page.locator("#resultSetSelect").selectOption("1");
  await expect(header).toHaveCount(0);
  await send({ event: "row", index: 1, row: [
    { kind: "literal", text: "123", family: "integer" },
  ] });
  await expect(header).toHaveText("integer");
  await expect(badges).toHaveCount(0);
  await send(
    { event: "row", index: 1, row: [
      { kind: "literal", text: "95%", family: "certainty" },
    ] },
    { event: "result_set_end", index: 1, row_count: 2 },
    { event: "multi_end", total_rows: 3 },
  );
  await send();
  await expect(header).toHaveText("certainty, integer");
  await expect(badges).toHaveText(["integer", "certainty"]);
});

test("edits, multiple result sets, errors, fresh databases, and reset work", async ({
  page,
}) => {
  await page.goto("/");
  const editor = page.locator("#query-editor");
  await editor.fill("not valid Traqula");
  await page.locator("#run-query").click();
  await expect(page.locator("#query-error")).toBeVisible();
  await expect(page.locator("#query-status")).toHaveText(
    "The query could not complete.",
  );
  await editor.fill(
    'add role scratch; add posit [{(+x, scratch)}, "<img src=x onerror=alert(1)>", @NOW]; search [{(?x, scratch)}, ?v, *] return ?v; search [{(?x, name)}, ?name, *] return ?name;',
  );
  await run(page);
  await expect(page.locator("#result-set-control")).toBeVisible();
  await expect(page.locator("#table-result")).toContainText(
    "<img src=x onerror=alert(1)>",
  );
  await expect(page.locator("#table-result img")).toHaveCount(0);
  await page.locator("#result-set").selectOption("1");
  await expect(page.locator("#table-result tbody tr")).toHaveCount(3);
  await editor.fill(
    "add role scratch; search [{(?x, scratch)}, ?v, *] return ?v;",
  );
  await run(page);
  await expect(page.locator("#table-result")).toContainText("No matching rows");
  await page.locator("#reset-query").click();
  await expect(editor).toHaveValue(/in effect/);
  await expect(page.locator("#result-placeholder")).toBeVisible();
  await run(page);
  await expect(page.locator("#table-result tbody tr")).toHaveCount(2);
});

test("a cancelled download can be retried without a page reload", async ({
  page,
}) => {
  await page.route("**/pkg/positorium_bg.wasm", async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 500));
    await route.continue().catch(() => {});
  });
  await page.goto("/");
  await page.locator("#run-query").click();
  await page.locator("#stop-query").click();
  await expect(page.locator("#query-status")).toHaveText("Query stopped.");
  await expect(page.locator("#run-query")).toBeEnabled();
  await run(page);
  await expect(page.locator("#table-result tbody tr")).toHaveCount(2);
});

test("a failed WASM download can recover on the next run", async ({ page }) => {
  await page.route("**/pkg/positorium_bg.wasm", (route) =>
    route.abort("failed"),
  );
  await page.goto("/");
  await page.locator("#run-query").click();
  await expect(page.locator("#query-error")).toBeVisible();
  await page.unroute("**/pkg/positorium_bg.wasm");
  await run(page);
  await expect(page.locator("#table-result tbody tr")).toHaveCount(2);
});

test("the illustration, copy action, and reduced motion are accessible", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  const slider = page.getByRole("slider", { name: "Assertion time" });
  await slider.focus();
  await slider.press("ArrowRight");
  await expect(slider).toHaveValue("2");
  await expect(slider).toHaveAttribute("aria-valuetext", /09:30 UTC/);
  await expect(
    page.locator('[data-assertion="support"] .assertion-state'),
  ).toHaveText("History · withdrawn");
  await expect(
    page.locator('[data-assertion="withdrawal"] .assertion-state'),
  ).toHaveText("Support withdrawn");
  await page.locator('[data-evidence-moment="3"]').click();
  await expect(page.locator('[data-evidence-moment="3"]')).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(
    await page
      .locator("#evidence-story")
      .evaluate((el) => el.getAnimations({ subtree: true }).length),
  ).toBe(0);
  await page.locator("#copy-install").click();
  await expect(page.locator("#copy-status")).toHaveText("Copied to clipboard");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
    "pip install --pre positorium",
  );
});

test("fixed posits and preserved assertions agree with WASM at every time cut", async ({
  page,
}) => {
  await page.goto("/");
  await page.evaluate(() => document.fonts.ready);
  const records = page.locator(".posit-card, .assertion-record");
  const original = await records.evaluateAll((elements) =>
    elements.map((el) => ({
      // Compare positions relative to the figure, independently of scroll position.
      y:
        el.getBoundingClientRect().top -
        el.closest("figure").getBoundingClientRect().top,
      height: el.getBoundingClientRect().height,
    })),
  );
  const immutable = await page
    .locator(
      ".posit-card, .assertion-source, .assertion-certainty, .assertion-record time",
    )
    .allTextContents();
  const cuts = ["09:00", "09:05", "09:30", "09:31"];
  for (const index of [0, 1, 2, 3, 1]) {
    await page.locator(`[data-evidence-moment="${index}"]`).click();
    await expect(records).toHaveCount(7);
    for (const record of await records.all())
      await expect(record).toBeVisible();
    expect(
      await page
        .locator(
          ".posit-card, .assertion-source, .assertion-certainty, .assertion-record time",
        )
        .allTextContents(),
    ).toEqual(immutable);
    expect(
      await records.evaluateAll((elements) =>
        elements.map((el) => ({
          y:
            el.getBoundingClientRect().top -
            el.closest("figure").getBoundingClientRect().top,
          height: el.getBoundingClientRect().height,
        })),
      ),
    ).toEqual(original);

    const shown = await page
      .locator('.assertion-record[data-state="effective"]')
      .evaluateAll((elements) =>
        elements
          .map((el) => [
            JSON.stringify(
              el
                .closest("article")
                .querySelector("h3")
                .textContent.replace(/[“”]/g, ""),
            ),
            el.querySelector(".assertion-certainty").textContent,
            `2026-01-12 ${el.querySelector("time").textContent}:00`,
          ])
          .sort(),
      );
    await page.locator("#query-editor").fill(`search ?claim = [
      {(?company, status)}, ?assessment, *
    ] in effect '2026-01-12 ${cuts[index]}:00', '2026-01-12 08:00:00'
      via [{(?claim, posit), (?source, ascertains)}, ?certainty, ?asserted]
    return ?assessment, ?certainty, ?asserted;`);
    await run(page);
    await page.getByRole("button", { name: "JSON", exact: true }).click();
    const output = JSON.parse(await page.locator("#json-result").innerText());
    const actual = output.result_sets[0].rows
      .map((row) => row.map((cell) => cell.text))
      .sort();
    expect(shown).toEqual(actual);
    await expect(page.locator("#evidence-count")).toHaveText(
      `${actual.length} effective ${actual.length === 1 ? "assertion" : "assertions"}`,
    );
  }
});

test("timeline playback can be paused, interrupted, and finishes without looping", async ({
  page,
}) => {
  await page.clock.install();
  await page.goto("/");
  const play = page.locator("#evidence-play");
  const slider = page.locator("#evidence-time");
  await play.click();
  await expect(slider).toHaveValue("0");
  await expect(play).toHaveText("Pause");
  await page.clock.fastForward(2600);
  await expect(slider).toHaveValue("1");
  await play.click();
  await page.clock.fastForward(6000);
  await expect(slider).toHaveValue("1");
  await expect(play).toHaveAttribute("aria-pressed", "false");
  await play.click();
  await page.locator('[data-evidence-moment="2"]').click();
  await page.clock.fastForward(6000);
  await expect(slider).toHaveValue("2");
  await expect(play).toHaveAttribute("aria-pressed", "false");
  await play.click();
  for (const index of [1, 2, 3]) {
    await page.clock.fastForward(2600);
    await expect(slider).toHaveValue(String(index));
  }
  await expect(play).toHaveText("Play changes");
  await page.clock.fastForward(6000);
  await expect(slider).toHaveValue("3");
});

test("the packaged full Studio runs locally and the Terrain workspace loads", async ({
  page,
  baseURL,
}) => {
  const external = [];
  page.on("request", (request) => {
    if (new URL(request.url()).origin !== new URL(baseURL).origin)
      external.push(request.url());
  });
  await page.goto("/studio.html");
  await expect(page.locator("#wasmMode")).toBeChecked();
  await expect(page.locator("#statusBar")).toContainText(
    "Quick example loaded",
  );
  await page.locator("#runBtn").click();
  await expect(page.locator("#statusBar")).toContainText("Query complete");
  await expect(page.locator("#resultsTable tbody")).toContainText(
    "needs review",
  );
  await page.locator("[data-workspace=terrain]").click();
  await expect(page.locator("#terrainView")).toBeVisible();
  await expect(page.locator("#terrainSourceText")).toContainText(
    "recorded posits",
  );
  await page
    .getByRole("link", { name: "Back to the Positorium website" })
    .click();
  await expect(page.locator("#hero-title")).toBeVisible();
  expect(external).toEqual([]);
});

for (const width of [320, 390, 768, 1024, 1440]) {
  test(`responsive layout at ${width}px has no document overflow`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    await page.evaluate(() => document.fonts.ready);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(width);
    await page.getByRole("link", { name: "Try it in your browser" }).click();
    await run(page);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(width);
    await expect(page.locator("#table-result tbody tr")).toHaveCount(2);
  });
}
