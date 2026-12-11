// Universal static release router for a shared Cloudflare R2 bucket.
//
// Default URL layout:
//   https://dl.example.com/<product>/...  -> r2://<bucket>/<product>/...
//   https://dl.example.com/shared/...     -> r2://<bucket>/shared/...
//
// Optional custom-domain mapping via env.DOMAIN_PREFIX_MAP (JSON object), e.g.:
//   {"inlay.si": "inlay"}
// maps https://inlay.si/releases/<path> (or /<path>) -> r2://<bucket>/inlay/<path>.

function resolveKey(url, env) {
  const raw = url.pathname.replace(/^\/+/, "");
  if (!raw || raw.endsWith("/")) return null;
  const segments = raw.split("/");
  if (segments.some((s) => !s || s === "." || s === "..")) return null;

  let map = {};
  if (env.DOMAIN_PREFIX_MAP) {
    try {
      map = JSON.parse(env.DOMAIN_PREFIX_MAP);
    } catch {
      return null;
    }
  }
  const productPrefix = map[url.hostname.toLowerCase()];
  if (typeof productPrefix === "string" && productPrefix.length > 0) {
    const cleanPrefix = productPrefix.replace(/^\/+|\/+$/g, "");
    const rel = raw.startsWith("releases/") ? raw.slice("releases/".length) : raw;
    if (!rel) return null;
    return `${cleanPrefix}/${rel}`;
  }
  return raw;
}

export default {
  async fetch(request, env) {
    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response("Method Not Allowed", {
        status: 405,
        headers: { Allow: "GET, HEAD" },
      });
    }

    const url = new URL(request.url);
    const key = resolveKey(url, env);
    if (!key) {
      return new Response("Not Found", { status: 404 });
    }

    const object = await env.RELEASES.get(key, {
      range: request.headers,
      onlyIf: request.headers,
    });
    if (!object) {
      return new Response("Not Found", { status: 404 });
    }

    const headers = new Headers();
    object.writeHttpMetadata(headers);
    headers.set("etag", object.httpEtag);
    headers.set("accept-ranges", "bytes");
    headers.set("x-content-type-options", "nosniff");
    if (!headers.has("cache-control")) {
      headers.set("cache-control", "public, max-age=300");
    }

    if (!("body" in object)) {
      return new Response(null, { status: 304, headers });
    }

    if (object.range) {
      const start = object.range.offset ?? 0;
      const end = start + (object.range.length ?? object.size) - 1;
      headers.set("content-range", `bytes ${start}-${end}/${object.size}`);
      headers.set("content-length", String(object.range.length ?? object.size));
      return new Response(request.method === "HEAD" ? null : object.body, {
        status: 206,
        headers,
      });
    }

    headers.set("content-length", String(object.size));
    return new Response(request.method === "HEAD" ? null : object.body, {
      status: 200,
      headers,
    });
  },
};
