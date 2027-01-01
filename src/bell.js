(async()=>{
 if(location.origin!=="https://www.figma.com")return null;
  const entities = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };
  const text = (blocks) =>
    (blocks ?? [])
      .map((block) => block?.html_text ?? "")
      .join("")
      .replace(/<br\s*\/?>/gi, " ")
      .replace(/<[^>]*>/g, "")
      .replace(/&(#x[\da-f]+|#\d+|\w+);/gi, (entity, name) => {
        if (name[0] !== "#") return entities[name.toLowerCase()] ?? entity;
        const code = name[1] === "x" || name[1] === "X" ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10);
        try {
          return String.fromCodePoint(code);
        } catch {
          return entity;
        }
      })
      .replace(/\s+/g, " ")
      .trim();
  const params = new URLSearchParams({ currentView: "fullscreen", appVersion: "1", clientType: "web", current_plan_id: "-1", is_plan_org: "false" });
  return fetch("/api/user_notifications/server_driven/plan?" + params, { credentials: "include", signal: AbortSignal.timeout(15000) })
    .then((response) => (response.ok ? response.json() : null))
    .then((feed) => {
      if (!Array.isArray(feed?.meta)) return;
      return feed.meta.slice(0,100).filter(item=>item?.notification_id!=null).map((item) => {
        const body = item?.preferred_attachments?.find((attachment) => attachment?.body)?.body ?? {};
        return {
          id: `${item?.notification_id}@${body.created_at ?? ""}`,
          unread: !!item?.is_unread,
          title: text(body.title).slice(0,400),
          subtitle: text(body.subtitle).slice(0,400),
          text: text(body.description).slice(0,400),
          link: (item?.deeplink?.href ?? "").slice(0,2048),
        };
      });
    }).catch(()=>null)
})()
