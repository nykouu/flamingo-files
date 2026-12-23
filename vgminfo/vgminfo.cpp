// SPDX-License-Identifier: GPL-3.0-or-later
// flamingo-vgminfo: what VGMTrans finds in a video game music file (PSF,
// SPC, NDS SDAT, GBA, PS2 and others), as one JSON object on stdout, for
// Flamingo Files' Info panel (crates/tuck-core/src/vgm.rs).
//
//   flamingo-vgminfo FILE
//
// {"tag": {"title", "artist", "game", "comment", "length"},
//  "files": [{"kind": "sequence" | "instruments" | "samples" | "other",
//             "name", "format", "tracks", "instruments", "samples"}],
//  "collections": ["name", …]}
//
// Exit 0 with what it found (maybe nothing: {"files": [], "collections": []}),
// 1 when the file can't be read.
// Uses VGMTrans's core (zlib licence, github.com/vgmtrans/vgmtrans).

#include "Root.h"
#include "LogItem.h"
#include "RawFile.h"
#include "VGMColl.h"
#include "VGMFile.h"
#include "VGMInstrSet.h"
#include "VGMMiscFile.h"
#include "VGMSampColl.h"
#include "VGMSeq.h"

#include <nlohmann/json.hpp>

#include <cstdio>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <string>

namespace {

class QuietRoot : public VGMRoot {
public:
  void UI_setRootPtr(VGMRoot** root) override { *root = this; }
  // (nothing on screen: the panel shows what is found, not the scan)
  void UI_log(LogItem*) override {}
  void UI_toast(std::string_view, ToastType, int) override {}
  std::filesystem::path UI_getSaveFilePath(const std::string& name, const std::string& ext) override {
    return std::filesystem::path(name).replace_extension(ext);
  }
  std::filesystem::path UI_getSaveDirPath(const std::filesystem::path&) override { return {}; }
};

QuietRoot root;

// (names and tags come from the files: keep them valid UTF-8 for JSON, as
// Latin-1 where they are not)
std::string text(const std::string& s) {
  auto valid = [](const std::string& t) {
    size_t i = 0;
    while (i < t.size()) {
      unsigned char c = t[i];
      size_t n = c < 0x80 ? 1 : (c >> 5) == 6 ? 2 : (c >> 4) == 14 ? 3 : (c >> 3) == 30 ? 4 : 0;
      if (!n || i + n > t.size()) return false;
      for (size_t k = 1; k < n; k++)
        if ((static_cast<unsigned char>(t[i + k]) >> 6) != 2) return false;
      i += n;
    }
    return true;
  };
  std::string out;
  if (valid(s)) {
    out = s;
  } else {
    for (unsigned char c : s) {
      if (c < 0x80) {
        out += static_cast<char>(c);
      } else {
        out += static_cast<char>(0xC0 | (c >> 6));
        out += static_cast<char>(0x80 | (c & 0x3F));
      }
    }
  }
  // (fixed-size fields are padded with spaces or zeros)
  while (!out.empty() && (out.back() == ' ' || out.back() == '\0')) out.pop_back();
  return out;
}

}  // namespace

int main(int argc, char* argv[]) {
  if (argc != 2) {
    std::fprintf(stderr, "usage: flamingo-vgminfo FILE\n");
    return 2;
  }
  // (VGMTrans's own messages go nowhere: stdout is the JSON)
  std::error_code ec;
  if (!std::filesystem::is_regular_file(argv[1], ec) || !std::ifstream(argv[1], std::ios::binary)) {
    std::cout << "{}\n";
    return 1;
  }
  std::cout.setstate(std::ios::failbit);
  // (false also when it finds no music in the file: an empty answer then)
  if (root.init()) {
    root.openRawFile(argv[1]);
  }
  nlohmann::json out = nlohmann::json::object();

  // The tags: the first file that has any (a PSF's are on the file its
  // loader makes from it)
  for (RawFile* raw : root.rawFiles()) {
    const VGMTag& t = raw->tag;
    if (t.hasTitle() || t.hasArtist() || t.hasAlbum() || t.hasComment() || t.hasLength()) {
      nlohmann::json tag = nlohmann::json::object();
      if (t.hasTitle()) tag["title"] = text(t.title);
      if (t.hasArtist()) tag["artist"] = text(t.artist);
      if (t.hasAlbum()) tag["game"] = text(t.album);
      if (t.hasComment()) tag["comment"] = text(t.comment);
      if (t.hasLength()) tag["length"] = t.length;
      out["tag"] = tag;
      break;
    }
  }

  nlohmann::json files = nlohmann::json::array();
  for (const auto& variant : root.vgmFiles()) {
    VGMFile* f = variantToVGMFile(variant);
    if (!f) continue;
    nlohmann::json j = {{"name", text(f->name())}, {"format", text(f->formatName())}};
    if (auto* seq = dynamic_cast<VGMSeq*>(f)) {
      j["kind"] = "sequence";
      // (0 where the format keeps its channels in one stream)
      j["tracks"] = seq->tracks().size();
    } else if (auto* set = dynamic_cast<VGMInstrSet*>(f)) {
      j["kind"] = "instruments";
      j["instruments"] = set->instrs().size();
    } else if (auto* samps = dynamic_cast<VGMSampColl*>(f)) {
      j["kind"] = "samples";
      j["samples"] = samps->sampleCount();
    } else {
      j["kind"] = "other";
    }
    files.push_back(j);
  }
  out["files"] = files;

  nlohmann::json colls = nlohmann::json::array();
  for (VGMColl* c : root.vgmColls()) colls.push_back(text(c->name()));
  out["collections"] = colls;

  std::cout.clear();
  std::cout << out.dump() << "\n";
  return 0;
}
