import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [apk, dexdump] = process.argv.slice(2);
if (!apk || !dexdump) throw new Error("Usage: verify-android-decoder.mjs <apk> <dexdump>");

// dexdump can't mmap dex files inside an APK on Windows, so extract them first.
const dir = mkdtempSync(join(tmpdir(), "vmax-dex-"));
let dex;
try {
  // Windows' bsdtar reads zips; a GNU tar earlier on PATH (Git Bash) does not.
  const unpack = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:/Windows", "System32", "tar.exe") : "unzip";
  execFileSync(unpack, process.platform === "win32" ? ["-xf", apk, "-C", dir, "classes*.dex"] : ["-q", apk, "classes*.dex", "-d", dir]);
  const files = readdirSync(dir).filter((name) => name.endsWith(".dex")).map((name) => join(dir, name));
  if (!files.length) throw new Error("Release APK contains no classes.dex");
  dex = execFileSync(dexdump, files, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
} finally {
  rmSync(dir, { recursive: true, force: true });
}
// The classes Rust calls; none of their method names overlap.
const classes = dex.split(/^Class #\d+/m).filter((entry) =>
  /^\s*Class descriptor\s*:\s*'Lcom\/vmax\/app\/(VmaxLowLatencyDecoder|VmaxUpdater|VmaxScreen|VmaxHost|VmaxPhone);'\s*$/m.test(entry)
);
const methods = new Map(
  [...classes.join("\n").matchAll(
    /^[ \t]*name[ \t]*:[ \t]*'([^']+)'\r?\n[ \t]*type[ \t]*:[ \t]*'([^']+)'\r?\n[ \t]*access[ \t]*:[^\r\n]*\bSTATIC\b/gm,
  )].map(([, name, descriptor]) => [name, descriptor]),
);

for (const [name, descriptor] of [
  ["onNativeVideoFrame", "([BJIIIZ)V"],
  ["layoutSurface", "(Landroid/app/Activity;Landroid/webkit/WebView;IIIIZ)V"],
  ["resetSession", "()V"],
  ["maxRefreshHz", "(Landroid/app/Activity;)I"],
  ["nativeReportDecoded", "(I)V"],
  ["nativeSmoothest", "()Z"],
  ["nativeNotifyFrameRendered", "(I)V"],
  ["setStreaming", "(Landroid/app/Activity;Landroid/webkit/WebView;Z)V"],
  ["setKeyboard", "(Landroid/app/Activity;Landroid/webkit/WebView;Z)V"],
  ["isChromebook", "(Landroid/app/Activity;)Z"],
  ["startSharing", "(Landroid/app/Activity;)Ljava/lang/String;"],
  ["screenSize", "()I"],
  ["startEncoder", "(IIII)Ljava/lang/String;"],
  ["setBitrate", "(I)V"],
  ["setPaused", "(Z)V"],
  ["requestKeyframe", "()V"],
  ["redraw", "()V"],
  ["stopSharing", "()V"],
  ["nativeEncoded", "([BZIII)V"],
  ["nativeEncoderFailed", "()V"],
  ["nativeSharingEnded", "()V"],
  ["setSmallWindow", "(Landroid/app/Activity;Landroid/webkit/WebView;Z)V"],
  ["clipboardStamp", "(Landroid/app/Activity;)J"],
  ["readClipboard", "(Landroid/app/Activity;)Ljava/lang/String;"],
  ["writeClipboard", "(Landroid/app/Activity;Ljava/lang/String;)V"],
  ["toGallery", "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Z"],
  ["install", "(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;"],
]) {
  if (methods.get(name) !== descriptor) {
    throw new Error(`Release APK is missing the JNI entry point ${name}${descriptor}`);
  }
}
console.log("Android decoder, screen, host and updater JNI entry points verified in the release APK.");
