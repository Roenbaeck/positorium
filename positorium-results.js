// Shared by Query Studio and the website playground. Older servers only send kind.
function renderResultTable(head, body, columns, rows) {
  function displayType(cell) {
    if (cell?.family === "time") return "time literal";
    return cell?.family || cell?.kind || "";
  }

  // Recompute for the visible result set, including when a later streamed row
  // introduces a second type and earlier rows also need badges.
  const types = columns.map(() => new Set());
  for (const row of rows) {
    row.forEach((cell, index) => {
      const type = displayType(cell);
      if (type) types[index].add(type);
    });
  }

  const header = document.createElement("tr");
  columns.forEach((column, index) => {
    const th = document.createElement("th");
    th.scope = "col";
    th.textContent = column;
    if (types[index].size) {
      const label = document.createElement("span");
      label.className = "column-type";
      label.textContent = [...types[index]].sort().join(", ");
      th.append(" ", label);
    }
    header.append(th);
  });
  head.replaceChildren(header);

  const fragment = document.createDocumentFragment();
  for (const row of rows) {
    const tr = document.createElement("tr");
    row.forEach((cell, index) => {
      const td = tr.insertCell();
      const type = displayType(cell);
      if (cell?.kind) td.dataset.kind = cell.kind;
      if (cell?.family) td.dataset.family = cell.family;
      if (types[index].size > 1 && type) {
        const badge = document.createElement("span");
        badge.className = "badge";
        badge.textContent = type;
        td.append(badge, " ");
      }
      td.append(cell?.text ?? String(cell));
    });
    fragment.append(tr);
  }
  body.replaceChildren(fragment);
}
