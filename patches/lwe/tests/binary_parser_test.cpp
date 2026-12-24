// The core's binary parsers (Data/Utils/BinaryReader, MemoryStream, Data/Parsers/PackageParser, TextureParser),
// compiled in from the source `scripts/lwe.sh test` built, fed malformed Workshop-style .pkg / .tex bytes: each must be
// refused with the parser's own exception, never read past its data, allocate what a bogus count asks for, hang or
// crash. Each case runs in a child process under a time limit so a crash or a spin is a FAIL, not the end of the run.
#include "WallpaperEngine/Data/Assets/Package.h"
#include "WallpaperEngine/Data/Assets/Texture.h"
#include "WallpaperEngine/Data/Parsers/PackageParser.h"
#include "WallpaperEngine/Data/Parsers/TextureParser.h"
#include "WallpaperEngine/Data/Utils/BinaryReader.h"
#include "WallpaperEngine/Data/Utils/MemoryStream.h"

#include <csignal>
#include <cstdio>
#include <cstring>
#include <functional>
#include <memory>
#include <new>
#include <stdexcept>
#include <string>

#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

using namespace WallpaperEngine::Data::Utils;
using namespace WallpaperEngine::Data::Parsers;

static int g_failed = 0;
static int g_passed = 0;

namespace {
void u32 (std::string& b, uint32_t v) {
    for (int i = 0; i < 4; i++) {
        b.push_back (static_cast<char> ((v >> (8 * i)) & 0xFF));
    }
}

// texture magics are read as 9 bytes and compared with strncmp (…, 9): 8 chars + NUL
void magic (std::string& b, const char* m) {
    b.append (m, 8);
    b.push_back ('\0');
}

std::shared_ptr<std::istream> streamOf (const std::string& bytes) {
    auto buf = std::make_unique<char[]> (bytes.size ());
    std::memcpy (buf.get (), bytes.data (), bytes.size ());
    return std::make_shared<MemoryStream> (std::move (buf), bytes.size ());
}

std::shared_ptr<BinaryReader> reader (const std::string& bytes) { return std::make_shared<BinaryReader> (streamOf (bytes)); }

// a single-mipmap texture; flags 0 = static, 4 = animated (IsGif)
std::string texture (uint32_t flags, int mipBytes, const std::string& payload) {
    std::string b;
    magic (b, "TEXV0005");
    magic (b, "TEXI0001");
    u32 (b, 0); // ARGB8888
    u32 (b, flags);
    u32 (b, 4);
    u32 (b, 4);
    u32 (b, 4);
    u32 (b, 4);
    u32 (b, 0);
    magic (b, "TEXB0001");
    u32 (b, 1); // images
    u32 (b, 1); // mipmaps
    u32 (b, 1); // width
    u32 (b, 1); // height
    u32 (b, static_cast<uint32_t> (mipBytes)); // TEXB0001: no compression field
    b += payload;
    return b;
}

std::string package (const std::string& fileList) {
    std::string b;
    u32 (b, 8);
    b += "PKGV0001";
    return b + fileList;
}

enum class Want { Value, Refused };

// runs `body` in a child: Value = it returns normally; Refused = it throws the parser's std::runtime_error (an
// allocation failure is not a refusal: it means the bogus size was believed)
void run (const char* name, Want want, const std::function<bool ()>& body) {
    fflush (stdout);
    const pid_t pid = fork ();
    if (pid == 0) {
        alarm (5);
        // a believed bogus size fails its allocation here rather than taking the machine's memory
        const rlimit as {1ull << 31, 1ull << 31};
        setrlimit (RLIMIT_AS, &as);
        int code;
        try {
            code = body () ? (want == Want::Value ? 0 : 3) : 4;
        } catch (const std::bad_alloc&) {
            code = 5;
        } catch (const std::runtime_error& e) {
            code = want == Want::Refused ? 0 : 6;
            if (code != 0) {
                printf ("    threw: %s\n", e.what ());
            }
        } catch (...) {
            code = 7;
        }
        fflush (stdout);
        _exit (code);
    }
    int status = 0;
    waitpid (pid, &status, 0);
    if (WIFEXITED (status) && WEXITSTATUS (status) == 0) {
        g_passed++;
        printf ("  ok   %s\n", name);
        return;
    }
    g_failed++;
    if (WIFSIGNALED (status)) {
        printf ("  FAIL %s: killed by signal %d (%s)\n", name, WTERMSIG (status), strsignal (WTERMSIG (status)));
        return;
    }
    static const char* why[] = {"", "", "", "returned instead of refusing", "returned the wrong value",
                                "allocated what the bogus size asked for (bad_alloc)", "refused valid input",
                                "threw something other than the parser's exception"};
    const int c = WEXITSTATUS (status);
    printf ("  FAIL %s: %s\n", name, c < 8 ? why[c] : "?");
}
} // namespace

int main () {
    run ("uint32_reads_whole", Want::Value, [] {
        std::string b;
        u32 (b, 0xDEADBEEF);
        return reader (b)->nextUInt32 () == 0xDEADBEEF;
    });
    run ("uint32_refuses_a_truncated_read", Want::Refused, [] {
        return reader (std::string ("\x11\x22", 2))->nextUInt32 () != 0;
    });
    run ("float_refuses_a_truncated_read", Want::Refused, [] { return reader ("ab")->nextFloat () != 0.5f; });
    run ("unterminated_string_ends_at_the_stream", Want::Value, [] {
        return reader ("abc")->nextNullTerminatedString () == "abc";
    });
    run ("sized_string_reads_whole", Want::Value, [] {
        std::string b;
        u32 (b, 3);
        b += "abc";
        return reader (b)->nextSizedString () == "abc";
    });
    run ("sized_string_refuses_a_length_past_the_stream", Want::Refused, [] {
        std::string b;
        u32 (b, 0xFFFFFFF0);
        return !reader (b)->nextSizedString ().empty ();
    });
    run ("memory_stream_seeks_inside", Want::Value, [] {
        auto r = reader (std::string (4, 'x'));
        r->base ().seekg (2, std::ios::beg);
        return r->base ().good () && r->base ().tellg () == 2;
    });
    run ("memory_stream_refuses_a_seek_outside", Want::Value, [] {
        auto r = reader (std::string (4, 'x'));
        r->base ().seekg (1000, std::ios::beg);
        return r->base ().fail ();
    });
    run ("package_with_no_files_parses", Want::Value, [] {
        std::string list;
        u32 (list, 0);
        return PackageParser::parse (streamOf (package (list))) != nullptr;
    });
    run ("package_refuses_a_file_count_past_the_stream", Want::Refused, [] {
        std::string list;
        u32 (list, 0xFFFFFFFF);
        return PackageParser::parse (streamOf (package (list))) != nullptr;
    });
    run ("package_refuses_a_truncated_entry", Want::Refused, [] {
        std::string list;
        u32 (list, 1);
        u32 (list, 200); // name length, then the stream ends
        list += "scene.json";
        return PackageParser::parse (streamOf (package (list))) != nullptr;
    });
    run ("texture_parses", Want::Value, [] {
        return TextureParser::parse (*reader (texture (0, 4, std::string (4, '\0')))) != nullptr;
    });
    run ("texture_refuses_a_negative_mipmap_size", Want::Refused, [] {
        return TextureParser::parse (*reader (texture (0, -1, ""))) != nullptr;
    });
    run ("texture_refuses_a_mipmap_past_the_stream", Want::Refused, [] {
        return TextureParser::parse (*reader (texture (0, 1 << 20, std::string (4, '\0')))) != nullptr;
    });
    run ("animated_texture_refuses_no_frames", Want::Refused, [] {
        std::string b = texture (4, 4, std::string (4, '\0'));
        magic (b, "TEXS0001");
        u32 (b, 0);
        return TextureParser::parse (*reader (b)) != nullptr;
    });
    printf ("binary_parser_test: %d passed, %d failed\n", g_passed, g_failed);
    return g_failed == 0 ? 0 : 1;
}
