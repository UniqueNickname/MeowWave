#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>
#include <onnxruntime_cxx_api.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <filesystem>
#include <iomanip>
#include <iostream>
#include <limits>
#include <locale>
#include <stdexcept>
#include <string_view>
#include <vector>

namespace {
using Microsoft::WRL::ComPtr;
constexpr DWORD stream = static_cast<DWORD>(MF_SOURCE_READER_FIRST_AUDIO_STREAM);
constexpr UINT32 sample_rate = 48'000;
constexpr size_t frames_per_window = 10 * sample_rate;
constexpr LONGLONG ticks_per_second = 10'000'000;
constexpr LONGLONG window_ticks = 10 * ticks_per_second;
constexpr size_t dimension = 512;

void check(HRESULT result, const char* operation) {
    if (FAILED(result)) {
        std::cerr << operation << " failed (" << std::hex << result << ")\n";
        throw std::runtime_error(operation);
    }
}

class MediaRuntime {
public:
    MediaRuntime() {
        check(CoInitializeEx(nullptr, COINIT_MULTITHREADED), "initialize COM");
        const auto started = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        if (FAILED(started)) {
            CoUninitialize();
            check(started, "initialize Media Foundation");
        }
    }
    ~MediaRuntime() {
        MFShutdown();
        CoUninitialize();
    }
    MediaRuntime(const MediaRuntime&) = delete;
    MediaRuntime& operator=(const MediaRuntime&) = delete;
};

class AudioReader {
    ComPtr<IMFSourceReader> reader_;

    void verify_format() const {
        ComPtr<IMFMediaType> type;
        check(reader_->GetCurrentMediaType(stream, &type), "read decoded format");
        GUID subtype{};
        UINT32 rate = 0, channels = 0;
        check(type->GetGUID(MF_MT_SUBTYPE, &subtype), "read sample type");
        check(type->GetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, &rate), "read sample rate");
        check(type->GetUINT32(MF_MT_AUDIO_NUM_CHANNELS, &channels), "read channel count");
        if (subtype != MFAudioFormat_Float || rate != sample_rate || channels != 1) {
            throw std::runtime_error("decoder did not provide mono 48 kHz float audio");
        }
    }

public:
    explicit AudioReader(const std::filesystem::path& audio) {
        check(MFCreateSourceReaderFromURL(audio.c_str(), nullptr, &reader_), "open audio");
        check(reader_->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE), "disable other streams");
        check(reader_->SetStreamSelection(stream, TRUE), "select audio stream");
        ComPtr<IMFMediaType> format;
        check(MFCreateMediaType(&format), "create audio format");
        check(format->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio), "set audio format");
        check(format->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_Float), "set float samples");
        check(format->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, 1), "set mono");
        check(format->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, sample_rate), "set sample rate");
        check(format->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 32), "set sample size");
        check(format->SetUINT32(MF_MT_AUDIO_BLOCK_ALIGNMENT, sizeof(float)), "set block alignment");
        check(format->SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND, sample_rate * sizeof(float)), "set byte rate");
        check(reader_->SetCurrentMediaType(stream, nullptr, format.Get()), "configure decoder");
        verify_format();
    }

    std::vector<LONGLONG> offsets() const {
        PROPVARIANT value{};
        const auto status = reader_->GetPresentationAttribute(
            static_cast<DWORD>(MF_SOURCE_READER_MEDIASOURCE), MF_PD_DURATION, &value);
        const auto duration = SUCCEEDED(status) && value.vt == VT_UI8
            && value.uhVal.QuadPart <= static_cast<ULONGLONG>(std::numeric_limits<LONGLONG>::max())
            ? static_cast<LONGLONG>(value.uhVal.QuadPart) : 0;
        PropVariantClear(&value);
        if (duration < 2 * window_ticks) return {0};
        const auto span = duration - window_ticks;
        if (duration < 3 * window_ticks) return {0, span};
        return {span / 10, span / 2, span - span / 10};
    }

    std::vector<float> window(LONGLONG start) const {
        if (start > 0) {
            PROPVARIANT position{};
            position.vt = VT_I8;
            position.hVal.QuadPart = start;
            check(reader_->SetCurrentPosition(GUID_NULL, position), "seek audio window");
        }
        std::vector<float> frames;
        frames.reserve(frames_per_window);
        while (frames.size() < frames_per_window) {
            DWORD flags = 0;
            LONGLONG timestamp = 0;
            ComPtr<IMFSample> sample;
            check(reader_->ReadSample(stream, 0, nullptr, &flags, &timestamp, &sample), "decode audio");
            if (flags & MF_SOURCE_READERF_ERROR) throw std::runtime_error("audio stream could not be decoded");
            if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) verify_format();
            if (sample) {
                ComPtr<IMFMediaBuffer> buffer;
                check(sample->ConvertToContiguousBuffer(&buffer), "read sample bytes");
                BYTE* data = nullptr;
                DWORD length = 0;
                check(buffer->Lock(&data, nullptr, &length), "lock sample bytes");
                const size_t count = length / sizeof(float);
                const double elapsed = (static_cast<double>(start) - static_cast<double>(timestamp)) / ticks_per_second;
                const size_t skipped = static_cast<size_t>(std::clamp(elapsed * sample_rate, 0.0, static_cast<double>(count)));
                const size_t copied = std::min(frames_per_window - frames.size(), count - skipped);
                if (copied > 0) {
                    const size_t destination = frames.size();
                    frames.resize(destination + copied);
                    std::memcpy(frames.data() + destination, data + skipped * sizeof(float), copied * sizeof(float));
                }
                check(buffer->Unlock(), "unlock sample bytes");
            }
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM) break;
        }
        return frames;
    }
};

void init_onnx(const std::filesystem::path& executable) {
    const auto dll = executable.parent_path() / L"onnxruntime.dll";
    const HMODULE module = LoadLibraryExW(dll.c_str(), nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!module) throw std::runtime_error("could not load the packaged ONNX runtime");
    const auto symbol = GetProcAddress(module, "OrtGetApiBase");
    if (!symbol) throw std::runtime_error("ONNX Runtime API not found");
    decltype(&OrtGetApiBase) get_api = nullptr;
    static_assert(sizeof(get_api) == sizeof(symbol));
    std::memcpy(&get_api, &symbol, sizeof(get_api));
    const OrtApi* api = get_api()->GetApi(ORT_API_VERSION);
    if (!api) throw std::runtime_error("ONNX Runtime API version mismatch");
    Ort::InitApi(api);
}

std::array<double, dimension> embed(const std::filesystem::path& model, const AudioReader& audio) {
    Ort::Env env(ORT_LOGGING_LEVEL_ERROR, "meowwave-analyzer");
    Ort::SessionOptions options;
    options.SetIntraOpNumThreads(1).SetInterOpNumThreads(1);
    options.SetExecutionMode(ORT_SEQUENTIAL).SetGraphOptimizationLevel(ORT_ENABLE_BASIC);
    options.DisableCpuMemArena();
    Ort::Session session(env, model.c_str(), options);
    const auto memory = Ort::MemoryInfo::CreateCpu(OrtDeviceAllocator, OrtMemTypeDefault);
    const std::array<int64_t, 2> shape{1, frames_per_window};
    const char* inputs[]{ "audio" };
    const char* outputs[]{ "embedding" };
    std::array<double, dimension> result{};
    for (const auto offset : audio.offsets()) {
        auto frames = audio.window(offset);
        for (auto& sample : frames) {
            sample = std::isfinite(sample) ? std::clamp(sample, -1.0F, 1.0F) : 0.0F;
        }
        if (std::none_of(frames.begin(), frames.end(), [](float sample) { return std::abs(sample) > 0.00001F; })) continue;
        const size_t length = frames.size();
        frames.resize(frames_per_window);
        // Repeat complete copies of short clips and zero-pad the remainder.
        for (size_t cursor = length; cursor + length <= frames.size(); cursor += length) {
            std::copy_n(frames.begin(), length, frames.begin() + cursor);
        }
        auto input = Ort::Value::CreateTensor<float>(memory, frames.data(), frames.size(), shape.data(), shape.size());
        const auto output = session.Run(Ort::RunOptions{nullptr}, inputs, &input, 1, outputs, 1);
        const auto type = output.front().GetTensorTypeAndShapeInfo();
        if (type.GetElementType() != ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT || type.GetElementCount() != dimension) {
            throw std::runtime_error("invalid CLAP output shape");
        }
        const float* vector = output.front().GetTensorData<float>();
        for (size_t i = 0; i < dimension; ++i) result[i] += vector[i];
    }
    double norm = 0;
    for (const auto value : result) norm += value * value;
    if (!std::isfinite(norm) || norm <= 0) throw std::runtime_error("empty or invalid audio embedding");
    norm = std::sqrt(norm);
    for (auto& value : result) value /= norm;
    return result;
}
}

int wmain(int argc, wchar_t** argv) {
    try {
        if (argc != 11 || std::wstring_view(argv[1]) != L"--model" || std::wstring_view(argv[3]) != L"--audio"
            || std::wstring_view(argv[5]) != L"--provider" || std::wstring_view(argv[6]) != L"cpu"
            || std::wstring_view(argv[7]) != L"--threads" || std::wstring_view(argv[8]) != L"1"
            || std::wstring_view(argv[9]) != L"--format" || std::wstring_view(argv[10]) != L"json") {
            throw std::runtime_error("expected --model MODEL --audio AUDIO --provider cpu --threads 1 --format json");
        }
        const auto model = std::filesystem::canonical(argv[2]);
        const auto source = std::filesystem::canonical(argv[4]);
        if (!std::filesystem::is_regular_file(model) || !std::filesystem::is_regular_file(source)) {
            throw std::runtime_error("audio and model must be local files");
        }
        init_onnx(std::filesystem::canonical(argv[0]));
        const MediaRuntime runtime;
        const AudioReader audio(source);
        const auto embedding = embed(model, audio);
        std::cout.imbue(std::locale::classic());
        std::cout << std::setprecision(9) << "{\"vector\":[";
        for (size_t i = 0; i < embedding.size(); ++i) {
            if (i != 0) std::cout << ',';
            std::cout << embedding[i];
        }
        std::cout << "]}\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
