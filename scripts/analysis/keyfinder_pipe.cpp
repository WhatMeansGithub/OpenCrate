// libKeyFinder (GPL-3) as a key tool for `analysis_bench keys`
// (developer tool). Reads: uint32 sample rate, then 16-bit interleaved
// stereo until EOF. Prints the key it finds ("Am", "Db", ...; "-" for
// silence).
//
//   brew install libkeyfinder
//   clang++ -std=c++17 -O2 -I/opt/homebrew/include keyfinder_pipe.cpp \
//       -L/opt/homebrew/lib -lkeyfinder -o keyfinder_pipe
#include <keyfinder/keyfinder.h>
#include <cstdint>
#include <cstdio>
#include <vector>
int main() {
  uint32_t rate = 0;
  if (fread(&rate, 4, 1, stdin) != 1) return 1;
  std::vector<int16_t> s;
  int16_t buf[65536];
  size_t n;
  while ((n = fread(buf, 2, 65536, stdin)) > 0) s.insert(s.end(), buf, buf + n);
  KeyFinder::AudioData a;
  a.setFrameRate(rate);
  a.setChannels(2);
  a.addToSampleCount(s.size());
  for (size_t i = 0; i < s.size(); i++) a.setSample(i, s[i] / 32768.0);
  KeyFinder::KeyFinder f;
  KeyFinder::key_t k = f.keyOfAudio(a);
  static const char* names[] = {"A","Am","Bb","Bbm","B","Bm","C","Cm","Db","Dbm","D","Dm",
                                "Eb","Ebm","E","Em","F","Fm","Gb","Gbm","G","Gm","Ab","Abm","-"};
  printf("%s\n", names[k]);
  return 0;
}
