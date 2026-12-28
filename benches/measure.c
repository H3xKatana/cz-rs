/* Runs a command once and writes "<wall ns> <cpu ns> <peak KiB> <exit code>" to the file in $OUT.
   A separate small program, because a child of Python starts with Python's own peak memory. */
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static long long ns(long long s, long long n) { return s * 1000000000LL + n; }

int main(int argc, char **argv) {
    struct timespec a, b;
    struct rusage u;
    int status;
    const char *path = getenv("OUT");
    if (argc < 2 || !path) return 2;
    clock_gettime(CLOCK_MONOTONIC, &a);
    pid_t pid = vfork();
    if (pid == 0) {
        execvp(argv[1], argv + 1);
        _exit(127);
    }
    if (pid < 0 || wait4(pid, &status, 0, &u) < 0) return 2;
    clock_gettime(CLOCK_MONOTONIC, &b);
    FILE *out = fopen(path, "w");
    if (!out) return 2;
    fprintf(out, "%lld %lld %ld %d\n", ns(b.tv_sec - a.tv_sec, b.tv_nsec - a.tv_nsec),
            ns(u.ru_utime.tv_sec + u.ru_stime.tv_sec, (u.ru_utime.tv_usec + u.ru_stime.tv_usec) * 1000LL),
            u.ru_maxrss, WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status));
    return fclose(out) ? 2 : 0;
}
