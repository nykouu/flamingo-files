// SPDX-License-Identifier: GPL-3.0-or-later
// flamingo-vgmplay: plays the PSF family's video game music into a WAV
// file, for Flamingo Files' Quick Look (crates/tuck-core/src/vgm.rs).
//
//   flamingo-vgmplay FILE OUT.wav [SECONDS]
//
// How long: SECONDS when given, else the file's own length and fade tags
// (psf_format.txt), else 2:30 and a 10 second fade. 44.1 kHz, 16-bit stereo.
// Exit 0 when written, 2 when the file is no format this plays, 1 when it
// can't be read or played.
//
// Formats: GSF (Game Boy Advance), on mGBA (MPL-2.0, mgba.io), loaded with
// psflib (MIT, github.com/kode54/psflib). The way mGBA is driven follows
// ZXTune's GSF player (GPL-3.0, github.com/vitamin-caig/zxtune).

#include <psflib.h>

#include <mgba/core/blip_buf.h>
#include <mgba/core/config.h>
#include <mgba/core/core.h>
#include <mgba/gba/core.h>
#include <mgba-util/vfs.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

namespace {

constexpr unsigned RATE = 44100;
constexpr double DEFAULT_LENGTH = 150, DEFAULT_FADE = 10;
// (no song plays longer than this: a tag that says hours is cut)
constexpr double MAX_SECONDS = 20 * 60;

// ---------------------------------------------------------------- psflib

void* file_open(void*, const char* path) { return std::fopen(path, "rb"); }
size_t file_read(void* buf, size_t size, size_t count, void* f) { return std::fread(buf, size, count, static_cast<FILE*>(f)); }
int file_seek(void* f, int64_t at, int whence) { return std::fseek(static_cast<FILE*>(f), static_cast<long>(at), whence); }
int file_close(void* f) { return std::fclose(static_cast<FILE*>(f)); }
long file_tell(void* f) { return std::ftell(static_cast<FILE*>(f)); }

const psf_file_callbacks FILES = {"/", nullptr, file_open, file_read, file_seek, file_close, file_tell};

// "2:30.5", "150", "1:02:05" → seconds; -1 when it says nothing
double parse_time(const char* s) {
  double total = 0, part = 0;
  bool any = false;
  for (const char* p = s; *p; p++) {
    if (*p == ':') {
      total = total * 60 + part;
      part = 0;
    } else if ((*p >= '0' && *p <= '9') || *p == '.' || *p == ',') {
      char* end = nullptr;
      std::string num(p);
      std::replace(num.begin(), num.end(), ',', '.');
      part = std::strtod(num.c_str(), &end);
      p += (end - num.c_str()) - 1;
      any = true;
    }
  }
  return any ? total * 60 + part : -1;
}

struct Tags {
  double length = -1, fade = -1;
};

int on_tag(void* ctx, const char* name, const char* value) {
  auto* t = static_cast<Tags*>(ctx);
  std::string n(name);
  std::transform(n.begin(), n.end(), n.begin(), ::tolower);
  if (n == "length") t->length = parse_time(value);
  if (n == "fade") t->fade = parse_time(value);
  return 0;
}

// ------------------------------------------------------------------ GSF

// The ROM the GSF and its libraries make: each program is u32 entry, u32
// load address, u32 size, then the bytes, laid at that address in the
// cartridge (or the work RAM, for multiboot ones)
struct GbaRom {
  std::vector<uint8_t> image;
  bool any = false;
};

int on_gsf(void* ctx, const uint8_t* exe, size_t size, const uint8_t*, size_t) {
  auto* rom = static_cast<GbaRom*>(ctx);
  if (size < 12) return -1;
  auto word = [&](size_t at) { return uint32_t(exe[at]) | uint32_t(exe[at + 1]) << 8 | uint32_t(exe[at + 2]) << 16 | uint32_t(exe[at + 3]) << 24; };
  uint32_t offset = word(4) & 0x01FFFFFF, length = word(8);
  if (length > size - 12 || offset + uint64_t(length) > 0x02000000) return -1;
  if (rom->image.size() < offset + length) rom->image.resize(offset + length);
  std::memcpy(rom->image.data() + offset, exe + 12, length);
  rom->any = true;
  return 0;
}

bool render_gsf(const GbaRom& rom, size_t frames, size_t fade_from, FILE* out) {
  mCore* core = GBACoreCreate();
  if (!core || !core->init(core)) return false;
  mCoreInitConfig(core, nullptr);
  mCoreOptions opts{};
  opts.useBios = false;
  opts.skipBios = true;
  opts.sampleRate = RATE;
  opts.audioBuffers = 2048;
  // (its full volume: 0 is silence, and a zeroed option is 0)
  opts.volume = 0x100;
  mCoreConfigLoadDefaults(&core->config, &opts);
  mCoreLoadConfig(core);
  // (mGBA keeps the ROM's memory: a copy that lives as long as the core)
  std::vector<uint8_t> image = rom.image;
  VFile* vf = VFileFromConstMemory(image.data(), image.size());
  if (!vf || !core->loadROM(core, vf)) {
    core->deinit(core);
    return false;
  }
  core->reset(core);
  core->setAudioBufferSize(core, 2048);
  // (each frame is drawn too: somewhere to draw it, never shown)
  static std::vector<uint32_t> video(256 * 256);
  core->setVideoBuffer(core, reinterpret_cast<color_t*>(video.data()), 256);
  blip_t* left = core->getAudioChannel(core, 0);
  blip_t* right = core->getAudioChannel(core, 1);
  const double clock = core->frequency(core);
  blip_set_rates(left, clock, RATE);
  blip_set_rates(right, clock, RATE);

  std::vector<int16_t> l(4096), r(4096), pcm(8192);
  size_t written = 0;
  while (written < frames) {
    core->runFrame(core);
    for (;;) {
      int avail = std::min(blip_samples_avail(left), blip_samples_avail(right));
      if (avail <= 0) break;
      avail = std::min<int>(avail, int(l.size()));
      blip_read_samples(left, l.data(), avail, false);
      blip_read_samples(right, r.data(), avail, false);
      size_t n = std::min<size_t>(avail, frames - written);
      for (size_t i = 0; i < n; i++) {
        // (the fade: linear, over the tag's fade)
        double gain = written + i < fade_from ? 1.0 : 1.0 - double(written + i - fade_from) / double(frames - fade_from);
        pcm[2 * i] = int16_t(l[i] * gain);
        pcm[2 * i + 1] = int16_t(r[i] * gain);
      }
      if (std::fwrite(pcm.data(), 4, n, out) != n) {
        core->deinit(core);
        return false;
      }
      written += n;
      if (written >= frames) break;
    }
  }
  core->deinit(core);
  return true;
}

// ------------------------------------------------------------------ WAV

void put32(FILE* f, uint32_t v) {
  uint8_t b[4] = {uint8_t(v), uint8_t(v >> 8), uint8_t(v >> 16), uint8_t(v >> 24)};
  std::fwrite(b, 1, 4, f);
}
void put16(FILE* f, uint16_t v) {
  uint8_t b[2] = {uint8_t(v), uint8_t(v >> 8)};
  std::fwrite(b, 1, 2, f);
}

void wav_header(FILE* f, size_t frames) {
  uint32_t bytes = uint32_t(frames * 4);
  std::fwrite("RIFF", 1, 4, f);
  put32(f, 36 + bytes);
  std::fwrite("WAVEfmt ", 1, 8, f);
  put32(f, 16);
  put16(f, 1);
  put16(f, 2);
  put32(f, RATE);
  put32(f, RATE * 4);
  put16(f, 4);
  put16(f, 16);
  std::fwrite("data", 1, 4, f);
  put32(f, bytes);
}

}  // namespace

int main(int argc, char* argv[]) {
  if (argc < 3 || argc > 4) {
    std::fprintf(stderr, "usage: flamingo-vgmplay FILE OUT.wav [SECONDS]\n");
    return 2;
  }
  uint8_t head[4] = {};
  FILE* in = std::fopen(argv[1], "rb");
  if (!in) return 1;
  size_t got = std::fread(head, 1, 4, in);
  std::fclose(in);
  if (got < 4 || std::memcmp(head, "PSF", 3) != 0) return 2;
  const uint8_t version = head[3];
  if (version != 0x22) return 2;

  GbaRom rom;
  Tags tags;
  if (psf_load(argv[1], &FILES, version, on_gsf, &rom, on_tag, &tags, 0, nullptr, nullptr) <= 0 || !rom.any) return 1;
  double length = tags.length > 0 ? tags.length : DEFAULT_LENGTH;
  double fade = tags.fade >= 0 ? tags.fade : (tags.length > 0 ? 0 : DEFAULT_FADE);
  if (argc == 4) {
    length = std::strtod(argv[3], nullptr);
    fade = 0;
  }
  length = std::min(length, MAX_SECONDS);
  const size_t frames = size_t((length + fade) * RATE);
  const size_t fade_from = size_t(length * RATE);
  if (frames == 0) return 1;

  // (written beside its name first: a half-written file is never played)
  std::string part = std::string(argv[2]) + ".part";
  FILE* out = std::fopen(part.c_str(), "wb");
  if (!out) return 1;
  wav_header(out, frames);
  bool ok = render_gsf(rom, frames, fade_from, out);
  ok = std::fclose(out) == 0 && ok;
  if (!ok || std::rename(part.c_str(), argv[2]) != 0) {
    std::remove(part.c_str());
    return 1;
  }
  return 0;
}
