/**
 * Picks the built-in preset that best fits this PC.
 *
 * The inputs are things the app can see without asking: the GPUs that can
 * encode, the CPU core count, the screen's refresh rate and size, and the
 * upload speed the user entered for the host. Anything unknown counts against
 * the heavier presets, so a guess never asks for more than the PC can give.
 */
export interface EncoderGpu {
  name: string;
  vendor_id: number;
}

export interface PcFacts {
  gpus: EncoderGpu[];
  cores: number;
  /** Measured screen refresh rate in Hz, or 0 when unknown. */
  refreshHz: number;
  /** Screen width in physical pixels. */
  screenWidth: number;
  /** Upload speed the user set for hosting, in Mbps. */
  uploadMbps: number;
}

export interface Recommendation {
  id: "gaming_1080p60" | "competitive_1080p120" | "lan_1440p120";
  /** A few words on why, shown as the chip's tooltip. */
  reason: string;
}

const NVIDIA = 0x10de;
const AMD = 0x1002;
const INTEL = 0x8086;

/** True for a GPU whose hardware encoder keeps up with 120 FPS. */
export function isStrongEncoder(gpu: EncoderGpu): boolean {
  const name = gpu.name.toLowerCase();
  if (gpu.vendor_id === NVIDIA) return /rtx|gtx 16|quadro|rtx a/.test(name) || !/gt \d|mx\d/.test(name);
  if (gpu.vendor_id === AMD) return /rx \d{4}|rx \d{3}m|radeon 7[0-9]{2}m|radeon 8[0-9]{2}m|radeon pro/.test(name);
  if (gpu.vendor_id === INTEL) return /arc/.test(name);
  return false;
}

export function recommendPreset(facts: PcFacts): Recommendation {
  const hardware = facts.gpus.some((gpu) => [NVIDIA, AMD, INTEL].includes(gpu.vendor_id));
  if (!hardware) return { id: "gaming_1080p60", reason: "No hardware encoder found, so 60 FPS is safest" };
  if (facts.cores > 0 && facts.cores <= 4) return { id: "gaming_1080p60", reason: "4 CPU cores or fewer, so 60 FPS is safest" };
  const strong = facts.gpus.some(isStrongEncoder);
  const fastScreen = facts.refreshHz >= 110;
  if (strong && fastScreen && facts.screenWidth >= 2560 && facts.uploadMbps >= 70) {
    return { id: "lan_1440p120", reason: "Strong GPU, 1440p high refresh screen and fast upload" };
  }
  if (strong && fastScreen && facts.uploadMbps >= 40) {
    return { id: "competitive_1080p120", reason: "Strong GPU, high refresh screen and 40 Mbps upload" };
  }
  if (strong && fastScreen) return { id: "gaming_1080p60", reason: "Raise upload speed to 40 Mbps for 120 FPS" };
  return { id: "gaming_1080p60", reason: "Fits this PC's GPU and screen" };
}

/** Measures the screen refresh rate from animation frames; 0 if it can't. */
export function measureRefreshHz(frames = 40): Promise<number> {
  if (typeof requestAnimationFrame !== "function") return Promise.resolve(0);
  return new Promise((resolve) => {
    const stamps: number[] = [];
    const timeout = setTimeout(() => resolve(0), 2000);
    const step = (time: number) => {
      stamps.push(time);
      if (stamps.length <= frames) {
        requestAnimationFrame(step);
        return;
      }
      clearTimeout(timeout);
      const gaps = stamps.slice(1).map((t, i) => t - stamps[i]).sort((a, b) => a - b);
      const median = gaps[Math.floor(gaps.length / 2)];
      resolve(median > 0 ? Math.round(1000 / median) : 0);
    };
    requestAnimationFrame(step);
  });
}
