import { X } from "lucide-react";
import { keyName, type StreamTools } from "../lib/useStreamTools";
import { Dialog } from "./Dialog";

/** Every shortcut, by where it works. */
export function ShortcutsDialog({ tools, onClose }: { tools: StreamTools; onClose: () => void }) {
  const release = localStorage.getItem("vmax.keyboard-release-key");
  const groups: [string, [string, string][]][] = [
    ["Anywhere in Desklasso", [
      ["Quick switcher", "Ctrl + K"],
      ["This list", "Ctrl + /"],
      ["Menu for what is under the mouse", "Right click"],
    ]],
    ["In a voice chat, also from other programs", [
      ["Mute or unmute", "Ctrl + Shift + F9"],
      ...tools.pushToTalk ? [["Push to talk", keyName(tools.talkKey)] as [string, string]] : [],
    ]],
    ["While you watch", [
      ["Stream menu", "Ctrl + Shift + Right click"],
      ["Next screen of the host", "Ctrl + Shift + D"],
      ["Performance numbers", "F6"],
      ["Voices over the game", "F7"],
      ["Hide or show everything over the picture", "F8"],
      ["Game overlay", "Ctrl + Shift + O"],
      ["Get your keyboard and mouse back", `Esc twice${release ? `, or Ctrl + Alt + ${release.replace(/^Key/, "")}` : ""}`],
    ]],
    ["While you host", [["Take control back from everyone", "Ctrl + Shift + Backspace"]]],
  ];
  return (
    <Dialog label="Shortcut keys" onClose={onClose}>
      <header className="vmax-dialog-head"><h2>Shortcut keys</h2><button type="button" className="vmax-icon-button" aria-label="Close" onClick={onClose}><X size={16} /></button></header>
      <div className="vmax-shortcuts">{groups.map(([title, keys]) => (
        <section key={title}><h3>{title}</h3>
          <dl>{keys.map(([what, key]) => <div key={what}><dt>{what}</dt><dd><kbd>{key}</kbd></dd></div>)}</dl></section>
      ))}</div>
    </Dialog>
  );
}
