self.addEventListener("install", () => {
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener("push", (event) => {
  let payload = {};
  if (event.data) {
    try {
      payload = event.data.json() ?? {};
    } catch {
      try {
        payload = { body: event.data.text() };
      } catch {
        payload = {};
      }
    }
  }

  const title =
    typeof payload.title === "string" && payload.title.trim() ? payload.title.trim() : "open-linklan";
  const body = typeof payload.body === "string" ? payload.body : "";
  const tag = typeof payload.tag === "string" && payload.tag.trim() ? payload.tag.trim() : undefined;
  const targetUrl = typeof payload.url === "string" && payload.url.trim() ? payload.url.trim() : "/";

  const options = {
    body,
    icon: "/icon-192.png",
    badge: "/icon-192.png",
    tag,
    data: {
      url: targetUrl,
      otp_code: typeof payload.otp_code === "string" ? payload.otp_code : null,
      kind: typeof payload.kind === "string" ? payload.kind : null,
      severity: typeof payload.severity === "string" ? payload.severity : null,
    },
  };

  event.waitUntil(self.registration.showNotification(title, options));
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const rawUrl =
    event.notification.data && typeof event.notification.data.url === "string"
      ? event.notification.data.url
      : "/";

  let targetUrl = `${self.location.origin}/`;
  try {
    const resolved = new URL(rawUrl, self.location.origin);
    if (resolved.origin === self.location.origin) {
      targetUrl = resolved.href;
    }
  } catch {
    targetUrl = `${self.location.origin}/`;
  }

  event.waitUntil(
    (async () => {
      const windowClients = await self.clients.matchAll({
        type: "window",
        includeUncontrolled: true,
      });
      const existing = windowClients.find((client) => client.url.startsWith(self.location.origin));
      if (existing) {
        if ("navigate" in existing && typeof existing.navigate === "function" && existing.url !== targetUrl) {
          try {
            await existing.navigate(targetUrl);
          } catch {
            // Focus existing client even if navigation is rejected.
          }
        }
        if ("focus" in existing && typeof existing.focus === "function") {
          await existing.focus();
        }
        return;
      }
      if (typeof self.clients.openWindow === "function") {
        await self.clients.openWindow(targetUrl);
      }
    })(),
  );
});
