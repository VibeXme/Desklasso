/*
 * Invites are vmax:// links, which chat apps show as plain text. The web form of the same invite
 * can be tapped anywhere: the page opens Desklasso, or offers the download. Everything secret is
 * behind the #, which browsers never send to the website.
 */
const PAGE = "https://vibexme.github.io/Desklasso/join.html#";
const APP = "vmax://join/";

export function webInvite(invite: string): string {
  return invite.toLowerCase().startsWith(APP) ? PAGE + invite.slice(APP.length) : invite;
}

/** The invite inside whatever was pasted: a web link, an app link, or a message around one. */
export function readInvite(text: string): string {
  const link = /(?:(?:vmax|desklasso):\/\/join\/|https:\/\/vibexme\.github\.io\/Desklasso\/join(?:\.html)?#)([^\s<>"]+)/i.exec(text);
  // A link at the end of a sentence brings its full stop along.
  return link ? APP + link[1].replace(/[.,;:!?)]+$/, "") : text.trim();
}
