// TCGplayer Mass Entry, one bad line at a time instead of the whole list.
//
// Mass Entry sends the whole list as one request to
//   POST https://mpgateway.tcgplayer.com/v1/cart/massentry/addtocartandretrieve
// and the server adds all of it or none of it: one unknown line fails every line. This script
// takes that request over. Run it on a Mass Entry page (as a bookmarklet: `mtg-set-cube
// bookmarklet` prints one), then click Add to Cart as usual. The page's request is held, never
// sent; its body supplies the list, the cart, and the Printing and Condition choices. The list then
// goes in batches of BATCH:
//   - a batch that fails naming lines (results[].errors[].inputErrors[].entry) drops those lines
//     and sends the rest again;
//   - a batch that fails without naming lines is halved, down to single lines, so a vague error
//     costs log2(BATCH) extra requests and never the batch.
// Every line is added or reported, with TCGplayer's reason. With nothing reported it opens the
// cart; otherwise the panel lists the rejects with a button that copies them, to fix and re-add.
//
// Observed 2026-12-03: a transforming card must be named by its front face ("Mayor of Avabruck",
// not "Mayor of Avabruck // Howlpack Alpha"), which fails as InvalidProduct, code CAPI-9.
(() => {
  const BATCH = 25;
  const ENDPOINT = /\/v1\/cart\/massentry\/addtocartandretrieve/;
  if (window.__mtgMassEntry) {
    window.__mtgMassEntry.panel.style.display = 'block';
    return;
  }

  const panel = document.createElement('div');
  panel.style.cssText =
    'position:fixed;right:16px;bottom:16px;z-index:2147483647;width:420px;max-height:60vh;overflow:auto;' +
    'background:#fff;color:#111;border:2px solid #1a3b8f;border-radius:8px;padding:12px;' +
    'font:13px/1.4 system-ui,sans-serif;box-shadow:0 4px 18px rgba(0,0,0,.25)';
  panel.innerHTML = '<b>Batched Mass Entry is on.</b><br>Click Add to Cart (and Add to Cart in the dialog).';
  document.body.appendChild(panel);
  const say = (html) => { panel.innerHTML = html; };
  const esc = (s) => String(s).replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c]);

  const proto = XMLHttpRequest.prototype;
  const open = proto.open, send = proto.send, setHeader = proto.setRequestHeader;
  const state = { panel, running: false };
  window.__mtgMassEntry = state;

  proto.open = function (method, url) {
    this.__mtgUrl = String(url);
    this.__mtgHeaders = [];
    return open.apply(this, arguments);
  };
  proto.setRequestHeader = function (k, v) {
    if (this.__mtgHeaders) this.__mtgHeaders.push([k, v]);
    return setHeader.apply(this, arguments);
  };
  proto.send = function (body) {
    if (this.__mtgOwn || !ENDPOINT.test(this.__mtgUrl || '')) return send.apply(this, arguments);
    if (state.running) return; // a second click while a run is going: hold it too
    let template;
    try { template = JSON.parse(body); } catch (e) { return send.apply(this, arguments); }
    run(this.__mtgUrl, this.__mtgHeaders, this.withCredentials, template);
    // The page's own request is never sent, so its spinner stays; the run reports in the panel.
  };

  const entryText = (p) =>
    `${p.quantity} ${p.name}` + (p.setCode ? ` [${p.setCode}]` : '') + (p.cardNumber ? ` ${p.cardNumber}` : '');

  // Does TCGplayer's echoed entry name this product? It echoes the line as typed, so compare the
  // quantity-and-name prefix and require a boundary after it (Fog must not match Fog Bank).
  const names = (entry, p) => {
    const head = `${p.quantity} ${p.name}`;
    if (!entry.startsWith(head)) return false;
    const rest = entry.slice(head.length);
    return (rest === '' || rest[0] === ' ') && (!p.setCode || rest.includes(`[${p.setCode}]`));
  };

  function post(url, headers, withCredentials, body) {
    return new Promise((resolve) => {
      const x = new XMLHttpRequest();
      x.__mtgOwn = true;
      open.call(x, 'POST', url);
      x.withCredentials = withCredentials;
      for (const [k, v] of headers) setHeader.call(x, k, v);
      x.onload = () => {
        let j = null;
        try { j = JSON.parse(x.responseText); } catch (e) { /* reported below */ }
        resolve({ status: x.status, json: j, text: x.responseText });
      };
      x.onerror = () => resolve({ status: 0, json: null, text: 'network error' });
      send.call(x, JSON.stringify(body));
    });
  }

  async function run(url, headers, withCredentials, template) {
    state.running = true;
    const all = template.products || [];
    const added = [], failed = [];
    let requests = 0;
    const show = (note) => say(
      `<b>Batched Mass Entry</b><br>${added.length} of ${all.length} lines added, ` +
      `${failed.length} rejected, ${requests} requests` + (note ? `<br>${esc(note)}` : ''));

    async function add(batch) {
      if (batch.length === 0) return;
      requests++;
      show(`sending ${batch.length}…`);
      const r = await post(url, headers, withCredentials, { ...template, products: batch });
      const res = r.json && r.json.results && r.json.results[0];
      if (res && res.success) {
        if (res.cartKey) template.cartKey = res.cartKey;
        added.push(...batch);
        return;
      }
      const errs = (res && res.errors) || [];
      const named = errs.flatMap((e) => e.inputErrors || []);
      const bad = new Map();
      for (const ie of named) {
        const p = batch.find((q) => !bad.has(q) && names(String(ie.entry || ''), q));
        if (p) bad.set(p, `${ie.errorType || 'error'}${ie.error ? ': ' + ie.error.trim() : ''}`);
      }
      if (bad.size > 0) {
        for (const [p, why] of bad) failed.push({ p, why });
        await add(batch.filter((q) => !bad.has(q)));
        return;
      }
      if (batch.length === 1) {
        const why = errs.map((e) => [e.code, e.message].filter(Boolean).join(' ')).join('; ') ||
          (r.json && r.json.errors && JSON.stringify(r.json.errors)) || `HTTP ${r.status}: ${r.text.slice(0, 200)}`;
        failed.push({ p: batch[0], why });
        return;
      }
      const mid = Math.ceil(batch.length / 2);
      await add(batch.slice(0, mid));
      await add(batch.slice(mid));
    }

    for (let i = 0; i < all.length; i += BATCH) await add(all.slice(i, i + BATCH));
    state.running = false;
    // For a run driven from outside the page (Claude in Chrome): what went in and what did not.
    window.__mtgResult = {
      lines: all.length, requests,
      added: added.map(entryText), failed: failed.map((f) => [entryText(f.p), f.why]),
    };

    if (failed.length === 0) {
      say(`<b>All ${all.length} lines added</b> in ${requests} requests. Opening the cart…`);
      setTimeout(() => { location.href = 'https://www.tcgplayer.com/cart'; }, 1200);
      return;
    }
    const list = failed.map((f) => entryText(f.p)).join('\n');
    say(`<b>${added.length} of ${all.length} lines added; ${failed.length} rejected.</b> ` +
      `<a href="https://www.tcgplayer.com/cart">Open the cart</a><br>` +
      '<ul style="margin:6px 0;padding-left:18px">' +
      failed.map((f) => `<li>${esc(entryText(f.p))}<br><small>${esc(f.why)}</small></li>`).join('') +
      '</ul><button id="mtg-me-copy">Copy rejected lines</button>');
    panel.querySelector('#mtg-me-copy').onclick = () => navigator.clipboard.writeText(list);
    console.log('[mtg mass entry] rejected:\n' + list);
  }
})();
