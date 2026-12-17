/*
 * Runs one ONNX model with deterministic inputs and reports latency and a
 * dump of every float output, so two builds of libonnxruntime (source-built
 * and upstream prebuilt) can be compared on the same model. Which library is
 * used is decided by the dynamic loader (--library-path / LD_LIBRARY_PATH).
 *
 *   ort-compare run MODEL ITERS THREADS OUT.bin NAME=d0,d1,... [NAME=...]
 *   ort-compare diff A.bin B.bin
 *
 * run:  float inputs get sin(i * 0.01) * 0.5, int64 inputs get 1 if the name
 *       contains "mask", else 1 + (i * 7919) % 1000. One warm-up run, then
 *       ITERS timed runs; prints min and median in ms. Session options match
 *       what iwannaread uses: intra-op THREADS, spinning off, ORT_ENABLE_ALL.
 * diff: prints, per output, the element count and the largest absolute and
 *       relative difference.
 */
#define _POSIX_C_SOURCE 200809L
#include <onnxruntime_c_api.h>

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static const OrtApi *api;

#define ORT(expr)                                                              \
  do {                                                                         \
    OrtStatus *status_ = (expr);                                               \
    if (status_ != NULL) {                                                     \
      fprintf(stderr, "%s: %s\n", #expr, api->GetErrorMessage(status_));       \
      exit(2);                                                                 \
    }                                                                          \
  } while (0)

static double now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6;
}

static int cmp_double(const void *a, const void *b) {
  double x = *(const double *)a, y = *(const double *)b;
  return (x > y) - (x < y);
}

static int run(int argc, char **argv) {
  if (argc < 6) {
    fprintf(stderr, "usage: ort-compare run MODEL ITERS THREADS OUT.bin "
                    "NAME=d0,d1,...\n");
    return 2;
  }
  const char *model = argv[2];
  int iters = atoi(argv[3]);
  int threads = atoi(argv[4]);
  const char *out_path = argv[5];

  OrtEnv *env;
  ORT(api->CreateEnv(ORT_LOGGING_LEVEL_ERROR, "ort-compare", &env));
  OrtSessionOptions *opts;
  ORT(api->CreateSessionOptions(&opts));
  ORT(api->SetIntraOpNumThreads(opts, threads));
  ORT(api->SetInterOpNumThreads(opts, 1));
  ORT(api->AddSessionConfigEntry(opts, "session.intra_op.allow_spinning", "0"));
  ORT(api->SetSessionGraphOptimizationLevel(opts, ORT_ENABLE_ALL));
  double t_load = now_ms();
  OrtSession *session;
  ORT(api->CreateSession(env, model, opts, &session));
  t_load = now_ms() - t_load;

  OrtAllocator *alloc;
  ORT(api->GetAllocatorWithDefaultOptions(&alloc));
  OrtMemoryInfo *mem;
  ORT(api->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &mem));

  size_t n_in, n_out;
  ORT(api->SessionGetInputCount(session, &n_in));
  ORT(api->SessionGetOutputCount(session, &n_out));
  char **in_names = calloc(n_in, sizeof *in_names);
  char **out_names = calloc(n_out, sizeof *out_names);
  OrtValue **inputs = calloc(n_in, sizeof *inputs);
  OrtValue **outputs = calloc(n_out, sizeof *outputs);
  void **buffers = calloc(n_in, sizeof *buffers);

  for (size_t i = 0; i < n_in; i++) {
    ORT(api->SessionGetInputName(session, i, alloc, &in_names[i]));
    OrtTypeInfo *ti;
    const OrtTensorTypeAndShapeInfo *tsi;
    ONNXTensorElementDataType type;
    ORT(api->SessionGetInputTypeInfo(session, i, &ti));
    ORT(api->CastTypeInfoToTensorInfo(ti, &tsi));
    ORT(api->GetTensorElementType(tsi, &type));
    api->ReleaseTypeInfo(ti);

    int64_t dims[8];
    size_t nd = 0;
    size_t len = strlen(in_names[i]);
    for (int a = 6; a < argc; a++) {
      if (strncmp(argv[a], in_names[i], len) == 0 && argv[a][len] == '=') {
        char *p = argv[a] + len + 1;
        while (*p && nd < 8) {
          dims[nd++] = strtoll(p, &p, 10);
          if (*p == ',')
            p++;
        }
      }
    }
    if (nd == 0) {
      fprintf(stderr, "no shape given for input %s\n", in_names[i]);
      return 2;
    }
    size_t count = 1;
    for (size_t d = 0; d < nd; d++)
      count *= (size_t)dims[d];
    if (type == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT) {
      float *b = malloc(count * sizeof *b);
      for (size_t k = 0; k < count; k++)
        b[k] = (float)(sin((double)k * 0.01) * 0.5);
      buffers[i] = b;
      ORT(api->CreateTensorWithDataAsOrtValue(mem, b, count * sizeof *b, dims,
                                              nd, type, &inputs[i]));
    } else if (type == ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64) {
      int64_t *b = malloc(count * sizeof *b);
      int mask = strstr(in_names[i], "mask") != NULL;
      for (size_t k = 0; k < count; k++)
        b[k] = mask ? 1 : 1 + (int64_t)((k * 7919) % 1000);
      buffers[i] = b;
      ORT(api->CreateTensorWithDataAsOrtValue(mem, b, count * sizeof *b, dims,
                                              nd, type, &inputs[i]));
    } else {
      fprintf(stderr, "input %s has unsupported type %d\n", in_names[i], type);
      return 2;
    }
  }
  for (size_t i = 0; i < n_out; i++)
    ORT(api->SessionGetOutputName(session, i, alloc, &out_names[i]));

  double *times = calloc((size_t)iters + 1, sizeof *times);
  for (int it = 0; it <= iters; it++) {
    for (size_t o = 0; o < n_out; o++) {
      if (outputs[o]) {
        api->ReleaseValue(outputs[o]);
        outputs[o] = NULL;
      }
    }
    double t0 = now_ms();
    ORT(api->Run(session, NULL, (const char *const *)in_names,
                 (const OrtValue *const *)inputs, n_in,
                 (const char *const *)out_names, n_out, outputs));
    times[it] = now_ms() - t0;
  }
  double first = times[0];
  qsort(times + 1, (size_t)iters, sizeof *times, cmp_double);

  FILE *f = fopen(out_path, "wb");
  if (!f) {
    perror(out_path);
    return 2;
  }
  uint32_t n32 = (uint32_t)n_out;
  fwrite(&n32, sizeof n32, 1, f);
  for (size_t o = 0; o < n_out; o++) {
    OrtTensorTypeAndShapeInfo *info;
    ONNXTensorElementDataType type;
    size_t count;
    ORT(api->GetTensorTypeAndShape(outputs[o], &info));
    ORT(api->GetTensorElementType(info, &type));
    ORT(api->GetTensorShapeElementCount(info, &count));
    api->ReleaseTensorTypeAndShapeInfo(info);
    uint64_t c64 = type == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT ? count : 0;
    fwrite(&c64, sizeof c64, 1, f);
    if (c64) {
      float *data;
      ORT(api->GetTensorMutableData(outputs[o], (void **)&data));
      fwrite(data, sizeof *data, count, f);
    }
    printf("output %s: type %d, %zu elements\n", out_names[o], type, count);
  }
  fclose(f);

  printf("version %s | load %.1f ms | first run %.1f ms | %d runs: min %.2f "
         "ms, median %.2f ms\n",
         OrtGetApiBase()->GetVersionString(), t_load, first, iters, times[1],
         times[1 + iters / 2]);

  for (size_t o = 0; o < n_out; o++) {
    api->ReleaseValue(outputs[o]);
    ORT(api->AllocatorFree(alloc, out_names[o]));
  }
  for (size_t i = 0; i < n_in; i++) {
    api->ReleaseValue(inputs[i]);
    free(buffers[i]);
    ORT(api->AllocatorFree(alloc, in_names[i]));
  }
  api->ReleaseMemoryInfo(mem);
  api->ReleaseSession(session);
  api->ReleaseSessionOptions(opts);
  api->ReleaseEnv(env);
  free(times);
  free(in_names);
  free(out_names);
  free(inputs);
  free(outputs);
  free(buffers);
  return 0;
}

static int diff(const char *pa, const char *pb) {
  FILE *a = fopen(pa, "rb"), *b = fopen(pb, "rb");
  if (!a || !b) {
    perror("open");
    return 2;
  }
  uint32_t na, nb;
  if (fread(&na, sizeof na, 1, a) != 1 || fread(&nb, sizeof nb, 1, b) != 1 ||
      na != nb) {
    printf("output counts differ\n");
    return 1;
  }
  int bad = 0;
  for (uint32_t o = 0; o < na; o++) {
    uint64_t ca, cb;
    if (fread(&ca, sizeof ca, 1, a) != 1 || fread(&cb, sizeof cb, 1, b) != 1 ||
        ca != cb) {
      printf("output %u: element counts differ\n", o);
      return 1;
    }
    double max_abs = 0, max_rel = 0, max_mag = 0;
    uint64_t identical = 0;
    for (uint64_t k = 0; k < ca; k++) {
      float x, y;
      if (fread(&x, sizeof x, 1, a) != 1 || fread(&y, sizeof y, 1, b) != 1)
        return 2;
      if (memcmp(&x, &y, sizeof x) == 0)
        identical++;
      double d = fabs((double)x - (double)y);
      double m = fmax(fabs((double)x), fabs((double)y));
      if (d > max_abs)
        max_abs = d;
      if (m > max_mag)
        max_mag = m;
      if (m > 1e-6 && d / m > max_rel)
        max_rel = d / m;
      if (isnan(x) != isnan(y))
        bad = 1;
    }
    printf("output %u: %llu floats, %llu bit-identical, max |a-b| %.3g, max "
           "rel %.3g, max |value| %.3g\n",
           o, (unsigned long long)ca, (unsigned long long)identical, max_abs,
           max_rel, max_mag);
  }
  fclose(a);
  fclose(b);
  return bad;
}

int main(int argc, char **argv) {
  api = OrtGetApiBase()->GetApi(ORT_API_VERSION);
  if (api == NULL)
    return 2;
  if (argc >= 2 && strcmp(argv[1], "run") == 0)
    return run(argc, argv);
  if (argc == 4 && strcmp(argv[1], "diff") == 0)
    return diff(argv[2], argv[3]);
  fprintf(stderr, "usage: ort-compare run|diff ...\n");
  return 2;
}
