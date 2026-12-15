// Runs the real glslc; if it fails with -O (a spirv-opt bug on duplicate RoundingModeRTE), retries without -O.
#include <windows.h>
#include <string>
static DWORD run(const std::string& args, bool hideErrors) {
    char self[MAX_PATH]; GetModuleFileNameA(nullptr, self, MAX_PATH);
    std::string dir(self); dir = dir.substr(0, dir.find_last_of("\\/"));
    std::string cmd = "\"" + dir + "\\glslc-real.exe\" " + args;
    STARTUPINFOA si{sizeof(si)}; PROCESS_INFORMATION pi{};
    SECURITY_ATTRIBUTES sa{sizeof(sa), nullptr, TRUE};
    HANDLE nul = INVALID_HANDLE_VALUE;
    if (hideErrors) {
        nul = CreateFileA("NUL", GENERIC_WRITE, FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, nullptr);
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        si.hStdError = nul;
    }
    if (!CreateProcessA(nullptr, cmd.data(), nullptr, nullptr, TRUE, 0, nullptr, nullptr, &si, &pi)) return 127;
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD code = 1; GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hProcess); CloseHandle(pi.hThread);
    if (nul != INVALID_HANDLE_VALUE) CloseHandle(nul);
    return code;
}
int main() {
    std::string line = GetCommandLineA();
    // Skip our own program name (possibly quoted).
    size_t i = line[0] == '"' ? line.find('"', 1) + 1 : line.find(' ');
    std::string args = i == std::string::npos || i >= line.size() ? "" : line.substr(i + 1);
    size_t at = (" " + args + " ").find(" -O ");
    bool optimized = at != std::string::npos;
    DWORD code = run(args, optimized);
    if (code != 0 && at != std::string::npos) {
        std::string padded = " " + args + " ";
        padded.erase(at, 3);
        code = run(padded, false);
    }
    return (int)code;
}
