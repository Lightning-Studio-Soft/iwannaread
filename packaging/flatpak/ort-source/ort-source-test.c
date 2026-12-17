/*
 * Smoke test for the source-built ONNX Runtime in the Flatpak.
 *
 * Checks, through the C API exactly as the `ort` crate (api-27) uses it:
 *   1. OrtGetApiBase()->GetVersionString() is "1.27.1";
 *   2. GetApi(27) returns a table (and GetApi(ORT_API_VERSION) too);
 *   3. the CPU execution provider is available;
 *   4. an OrtEnv and an OrtSession can be created from a model, and one Run
 *      gives the expected output.
 *
 * The model is ONNX Runtime's own onnxruntime/test/testdata/mul_1.onnx
 * (v1.27.1, MIT licence, sha256
 * 71f431c4e9321ec6fbeb158d02ed240459a7dcc98673fa79a4f439ce42efaf10), embedded
 * below: Y = X * W, W = [[1,2],[3,4],[5,6]], X and Y float[3,2]. ONNX Runtime's
 * C API tests feed X = 1..6 and expect Y = 1,4,9,16,25,36.
 *
 * Exit status 0 means every check passed.
 */
#include <onnxruntime_c_api.h>

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static const unsigned char mul_1_onnx[] = {
    0x08, 0x03, 0x12, 0x06, 0x63, 0x68, 0x65, 0x6e, 0x74, 0x61, 0x3a, 0x70,
    0x0a, 0x15, 0x0a, 0x01, 0x58, 0x0a, 0x01, 0x57, 0x12, 0x01, 0x59, 0x1a,
    0x05, 0x6d, 0x75, 0x6c, 0x5f, 0x31, 0x22, 0x03, 0x4d, 0x75, 0x6c, 0x12,
    0x08, 0x6d, 0x75, 0x6c, 0x20, 0x74, 0x65, 0x73, 0x74, 0x2a, 0x23, 0x08,
    0x03, 0x08, 0x02, 0x10, 0x01, 0x22, 0x18, 0x00, 0x00, 0x80, 0x3f, 0x00,
    0x00, 0x00, 0x40, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x80, 0x40, 0x00,
    0x00, 0xa0, 0x40, 0x00, 0x00, 0xc0, 0x40, 0x42, 0x01, 0x57, 0x5a, 0x13,
    0x0a, 0x01, 0x58, 0x12, 0x0e, 0x0a, 0x0c, 0x08, 0x01, 0x12, 0x08, 0x0a,
    0x02, 0x08, 0x03, 0x0a, 0x02, 0x08, 0x02, 0x62, 0x13, 0x0a, 0x01, 0x59,
    0x12, 0x0e, 0x0a, 0x0c, 0x08, 0x01, 0x12, 0x08, 0x0a, 0x02, 0x08, 0x03,
    0x0a, 0x02, 0x08, 0x02, 0x42, 0x04, 0x0a, 0x00, 0x10, 0x07};

static const OrtApi *api;
static int failures;

#define CHECK(cond, ...)                                                       \
  do {                                                                         \
    if (cond) {                                                                \
      printf("ok    ");                                                        \
    } else {                                                                   \
      printf("FAIL  ");                                                        \
      failures++;                                                              \
    }                                                                          \
    printf(__VA_ARGS__);                                                       \
    printf("\n");                                                              \
  } while (0)

/* Runs an OrtApi call; on error prints it and returns 1 from main. */
#define ORT(expr)                                                              \
  do {                                                                         \
    OrtStatus *status_ = (expr);                                               \
    if (status_ != NULL) {                                                     \
      printf("FAIL  %s: %s\n", #expr, api->GetErrorMessage(status_));          \
      api->ReleaseStatus(status_);                                             \
      return 1;                                                                \
    }                                                                          \
  } while (0)

int main(void) {
  const OrtApiBase *base = OrtGetApiBase();
  if (base == NULL) {
    printf("FAIL  OrtGetApiBase() returned NULL\n");
    return 1;
  }

  const char *version = base->GetVersionString();
  CHECK(version != NULL && strcmp(version, "1.27.1") == 0,
        "GetVersionString() = \"%s\" (want \"1.27.1\")",
        version ? version : "(null)");

  api = base->GetApi(27);
  CHECK(api != NULL, "GetApi(27) = %p (want non-NULL)", (const void *)api);
  if (api == NULL)
    return 1;
  const OrtApi *api_hdr = base->GetApi(ORT_API_VERSION);
  CHECK(api_hdr != NULL, "GetApi(ORT_API_VERSION = %d) = %p", ORT_API_VERSION,
        (const void *)api_hdr);

  printf("info  build: %s\n", api->GetBuildInfoString());

  char **providers = NULL;
  int n_providers = 0;
  ORT(api->GetAvailableProviders(&providers, &n_providers));
  int has_cpu = 0;
  for (int i = 0; i < n_providers; i++) {
    printf("info  provider[%d]: %s\n", i, providers[i]);
    if (strcmp(providers[i], "CPUExecutionProvider") == 0)
      has_cpu = 1;
  }
  CHECK(has_cpu, "CPUExecutionProvider available (%d provider(s))",
        n_providers);
  ORT(api->ReleaseAvailableProviders(providers, n_providers));

  OrtEnv *env = NULL;
  ORT(api->CreateEnv(ORT_LOGGING_LEVEL_WARNING, "ort-source-test", &env));
  CHECK(env != NULL, "CreateEnv");

  OrtSessionOptions *opts = NULL;
  ORT(api->CreateSessionOptions(&opts));
  ORT(api->SetIntraOpNumThreads(opts, 1));
  ORT(api->SetSessionGraphOptimizationLevel(opts, ORT_ENABLE_ALL));

  OrtSession *session = NULL;
  ORT(api->CreateSessionFromArray(env, mul_1_onnx, sizeof mul_1_onnx, opts,
                                  &session));
  CHECK(session != NULL, "CreateSessionFromArray (mul_1.onnx, %zu bytes)",
        sizeof mul_1_onnx);

  size_t n_in = 0, n_out = 0;
  ORT(api->SessionGetInputCount(session, &n_in));
  ORT(api->SessionGetOutputCount(session, &n_out));
  CHECK(n_in == 1 && n_out == 1, "inputs = %zu, outputs = %zu (want 1, 1)",
        n_in, n_out);

  OrtMemoryInfo *mem = NULL;
  ORT(api->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &mem));
  float x[6] = {1, 2, 3, 4, 5, 6};
  const int64_t shape[2] = {3, 2};
  OrtValue *input = NULL;
  ORT(api->CreateTensorWithDataAsOrtValue(mem, x, sizeof x, shape, 2,
                                          ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT,
                                          &input));

  const char *in_names[] = {"X"};
  const char *out_names[] = {"Y"};
  const OrtValue *inputs[] = {input};
  OrtValue *output = NULL;
  ORT(api->Run(session, NULL, in_names, inputs, 1, out_names, 1, &output));

  OrtTensorTypeAndShapeInfo *info = NULL;
  ORT(api->GetTensorTypeAndShape(output, &info));
  size_t count = 0, dims_n = 0;
  int64_t dims[2] = {0, 0};
  ONNXTensorElementDataType type;
  ORT(api->GetTensorShapeElementCount(info, &count));
  ORT(api->GetDimensionsCount(info, &dims_n));
  ORT(api->GetTensorElementType(info, &type));
  if (dims_n == 2)
    ORT(api->GetDimensions(info, dims, 2));
  api->ReleaseTensorTypeAndShapeInfo(info);
  CHECK(type == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT && dims_n == 2 &&
            dims[0] == 3 && dims[1] == 2 && count == 6,
        "output Y: float[%lld,%lld], %zu elements (want float[3,2], 6)",
        (long long)dims[0], (long long)dims[1], count);

  float *y = NULL;
  ORT(api->GetTensorMutableData(output, (void **)&y));
  const float want[6] = {1, 4, 9, 16, 25, 36};
  int match = count == 6;
  printf("info  Y =");
  for (size_t i = 0; i < count && i < 6; i++) {
    printf(" %g", (double)y[i]);
    if (fabsf(y[i] - want[i]) > 1e-6f)
      match = 0;
  }
  printf("\n");
  CHECK(match, "Run: Y = X * W matches 1 4 9 16 25 36");

  api->ReleaseValue(output);
  api->ReleaseValue(input);
  api->ReleaseMemoryInfo(mem);
  api->ReleaseSession(session);
  api->ReleaseSessionOptions(opts);
  api->ReleaseEnv(env);

  printf("%s (%d failure(s))\n", failures == 0 ? "PASS" : "FAIL", failures);
  return failures == 0 ? 0 : 1;
}
