//! Lumen Hyprland plugin.
//!
//! M4 scope: apply visual filters to individual windows through Hyprland's
//! window transformer pipeline. Filters are baked into a GLSL fragment shader
//! and only the target window texture is rendered through it.

#define WLR_USE_UNSTABLE

#include <algorithm>
#include <any>
#include <array>
#include <chrono>
#include <cctype>
#include <cmath>
#include <cstring>
#include <format>
#include <functional>
#include <memory>
#include <optional>
#include <ranges>
#include <sstream>
#include <string>
#include <tuple>
#include <unordered_map>
#include <variant>
#include <vector>

#define private public
#include <hyprland/src/Compositor.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowEffectsController.hpp>
#include <hyprland/src/desktop/view/window/WindowPresentation.hpp>
#include <hyprland/src/config/ConfigManager.hpp>
#include <hyprland/src/config/ConfigValue.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/helpers/MiscFunctions.hpp>
#include <hyprland/src/helpers/signal/Signal.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopManager.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopTimer.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/state/MonitorState.hpp>

#include "filters.hpp"
#include <hyprland/src/render/OpenGL.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/Shader.hpp>
#include <hyprland/src/render/pass/ClearPassElement.hpp>
#include <hyprland/src/render/pass/SurfacePassElement.hpp>
#include <hyprland/src/render/pass/TransformedWindowPassElement.hpp>
#include <hyprland/src/render/transformer/Transformer.hpp>
#include <hyprland/src/render/transformer/TransformerList.hpp>
#undef private

HANDLE PHANDLE = nullptr;

namespace {

constexpr int    DEFAULT_TRIAL_SECONDS  = 15;
constexpr int    MAX_TRIAL_SECONDS      = 300;
constexpr size_t MAX_STATES             = 32;
// Live parameter updates restart a nearly expired trial so continuous slider
// interaction never makes the filter vanish mid-drag.
constexpr float  TRIAL_KEEPALIVE_US     = 2'000'000.F;

constexpr const char* VERTEX_SHADER = R"#(#version 320 es

uniform mat3 proj;
uniform vec4 color;

in vec2 pos;
in vec2 texcoord;
in vec2 texcoordMatte;

out vec4 v_color;
out vec2 v_texcoord;
out vec2 v_texcoordMatte;

void main() {
    gl_Position = vec4(proj * vec3(pos, 1.0), 1.0);
    v_color = color;
    v_texcoord = texcoord;
    v_texcoordMatte = texcoordMatte;
}
)#";

std::string toLower(std::string value) {
    std::ranges::transform(value, value.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    return value;
}

// True while the global filter must be composed, so direct scanout is blocked.
bool g_systemScanoutBlocked = false;

// Drop the event loop's reference before the plugin's callback code can unload.
// Call only outside the timer callback; the loop owns a snapshot while firing.
void unregisterTimer(SP<CEventLoopTimer>& timer) {
    if (!timer)
        return;
    g_pEventLoopManager->removeTimer(timer);
    timer.reset();
}

class CLumenTransformer : public Render::IWindowTransformer {
  public:
    CLumenTransformer(PHLWINDOWREF window, std::string preset, int trialSeconds, SFilterParams params) :
        m_window(window), m_preset(std::move(preset)), m_params(params), m_confirmed(trialSeconds <= 0) {
        startTrial(trialSeconds);
    }

    ~CLumenTransformer() override {
        unregisterTimer(m_expiryTimer);
        if (m_shader) {
            Render::GL::g_pHyprOpenGL->makeEGLCurrent();
            m_shader->destroy();
            m_shader.reset();
        }
    }

    Render::SWindowTransformBuffer transform(Render::CRenderContext& ctx, const Render::SWindowTransformBuffer& in, const Render::SWindowTransformContext&) override {
        if (!active() || !in.framebuffer || !in.framebuffer->getTexture())
            return in;

        if (!m_shader && !compileShader())
            return in;

        const auto TEXTURE = in.framebuffer->getTexture();
        const auto SIZE    = in.framebuffer->m_size;
        if (SIZE.x <= 0 || SIZE.y <= 0)
            return in;

        const auto   PWINDOW        = m_window.lock();
        const double SCALE          = ctx.m_data.pMonitor ? ctx.m_data.pMonitor->m_scale : 1.0;
        const double ROUNDING       = PWINDOW ? PWINDOW->presentation().rounding() * SCALE : 0.0;
        const double ROUNDING_POWER = PWINDOW ? PWINDOW->presentation().roundingPower() : 2.0;

        const auto OUT = g_pHyprRenderer->getWorkBuffer(ctx, SIZE);
        if (!OUT)
            return {.framebuffer = in.framebuffer, .box = in.box, .success = false};

        Render::GL::CFramebufferBindingGuard bindings{g_pHyprRenderer->glBackend()};
        auto                         state = ctx.saveDrawState();

        g_pHyprRenderer->bindFB(ctx, OUT);
        ctx.m_data.damage          = CRegion{0, 0, SIZE.x, SIZE.y};
        ctx.m_data.fbSize          = SIZE;
        ctx.m_data.transformDamage = false;
        ctx.m_data.clipBox         = {};
        g_pHyprRenderer->setProjectionType(ctx, Render::RPT_EXPORT);
        g_pHyprRenderer->draw(ctx, CClearPassElement::SClearData{CHyprColor(0, 0, 0, 0)});

        const auto OLD_SHADER = Render::GL::g_pHyprOpenGL->m_finalScreenShader;
        const bool OLD_APPLY  = ctx.m_gl.applyFinalShader;
        Render::GL::g_pHyprOpenGL->m_finalScreenShader = m_shader;
        ctx.m_gl.applyFinalShader                      = true;

        // Bind before uploading uniforms: glUniform* targets the current program.
        Render::GL::g_pHyprOpenGL->useShader(m_shader);
        m_shader->setUniformFloat2(SHADER_WINDOW_TOP_LEFT, 0.F, 0.F);
        m_shader->setUniformFloat2(SHADER_WINDOW_BOTTOM_RIGHT, static_cast<GLfloat>(SIZE.x), static_cast<GLfloat>(SIZE.y));
        m_shader->setUniformFloat(SHADER_RADIUS, static_cast<GLfloat>(ROUNDING));
        m_shader->setUniformFloat(SHADER_ROUNDING_POWER, static_cast<GLfloat>(ROUNDING_POWER));
        if (m_brightnessLocation >= 0)
            glUniform1f(m_brightnessLocation, m_params.brightness);
        if (m_contrastLocation >= 0)
            glUniform1f(m_contrastLocation, m_params.contrast);
        if (m_saturationLocation >= 0)
            glUniform1f(m_saturationLocation, m_params.saturation);
        if (m_temperatureLocation >= 0)
            glUniform1f(m_temperatureLocation, m_params.temperature);

        Render::GL::g_pHyprOpenGL->renderTexture(ctx, TEXTURE, CBox{{}, SIZE},
                                                 Render::GL::CHyprOpenGLImpl::STextureRenderData{.damage = &ctx.m_data.damage, .a = 1.F});

        ctx.m_gl.applyFinalShader                      = OLD_APPLY;
        Render::GL::g_pHyprOpenGL->m_finalScreenShader = OLD_SHADER;

        return {.framebuffer = OUT, .box = in.box};
    }

    int priority() const override {
        return 50;
    }

    bool active() const override {
        if (!m_active)
            return false;
        if (!m_window.lock()) {
            m_active = false;
            return false;
        }
        return true;
    }

    bool blocksDirectScanout() const override {
        return active();
    }

    CBox transformedExtents(const CBox& currentBox) const override {
        return currentBox;
    }

    CBox sourceBoxForOutput(const CBox& outputBox, const CBox& inputBox) const override {
        return outputBox.intersection(inputBox);
    }

    CBox transformBoxForDamage(const CBox& currentBox) const override {
        return currentBox;
    }

    void confirm() {
        m_confirmed = true;
        unregisterTimer(m_expiryTimer);
    }

    void disable() {
        m_active = false;
    }

    // Updates the manual parameters in place. A positive trial restarts the
    // countdown; without one the timer keeps running, but a keepalive restarts
    // it near expiry so a long slider drag never removes the filter visibly.
    void updateParams(const SFilterParams& params, int trialSeconds) {
        m_params = params;
        if (trialSeconds > 0) {
            m_confirmed = false;
            startTrial(trialSeconds);
        }
        if (!m_confirmed) {
            if (trialSeconds <= 0 && m_expiryTimer && m_expiryTimer->armed() && m_expiryTimer->leftUs() < TRIAL_KEEPALIVE_US) {
                startTrial(m_trialSeconds);
            }
        }
        if (const auto WINDOW = m_window.lock())
            g_pHyprRenderer->damageWindow(WINDOW, true);
    }

    const std::string& preset() const {
        return m_preset;
    }

    const SFilterParams& params() const {
        return m_params;
    }

  private:
    void startTrial(int trialSeconds) {
        unregisterTimer(m_expiryTimer);

        const int seconds = std::clamp(trialSeconds, 0, MAX_TRIAL_SECONDS);
        if (m_confirmed || seconds <= 0)
            return;

        m_trialSeconds = seconds;
        m_expiryTimer  = Hyprutils::Memory::makeShared<CEventLoopTimer>(
            std::chrono::milliseconds(static_cast<int64_t>(seconds) * 1000),
            [this](SP<CEventLoopTimer>, void*) {
                if (!m_confirmed) {
                    m_active = false;
                    if (const auto WINDOW = m_window.lock())
                        g_pHyprRenderer->damageWindow(WINDOW, true);
                }
            },
            nullptr);
        g_pEventLoopManager->addTimer(m_expiryTimer);
    }

    bool compileShader() {
        const auto FILTER = findFilterShader(m_preset);
        if (!FILTER) {
            m_active = false;
            return false;
        }

        auto shader = Hyprutils::Memory::makeShared<CShader>();
        if (!shader->createProgram(VERTEX_SHADER, buildFragmentShader(*FILTER), true, false)) {
            m_active = false;
            return false;
        }
        m_shader                = shader;
        m_brightnessLocation    = glGetUniformLocation(m_shader->program(), "lumenBrightness");
        m_contrastLocation      = glGetUniformLocation(m_shader->program(), "lumenContrast");
        m_saturationLocation    = glGetUniformLocation(m_shader->program(), "lumenSaturation");
        m_temperatureLocation   = glGetUniformLocation(m_shader->program(), "lumenTemperature");
        return true;
    }

    PHLWINDOWREF        m_window;
    std::string         m_preset;
    SFilterParams       m_params;
    mutable bool        m_active       = true;
    mutable bool        m_confirmed    = false;
    int                 m_trialSeconds = 0;
    SP<CEventLoopTimer> m_expiryTimer;
    SP<CShader>         m_shader;
    GLint               m_brightnessLocation  = -1;
    GLint               m_contrastLocation    = -1;
    GLint               m_saturationLocation  = -1;
    GLint               m_temperatureLocation = -1;
};

// A pass-through transformer whose only job is to keep a fullscreen window out
// of direct scanout while the global filter needs the final composition pass.
class CLumenDirectScanoutBlocker : public Render::IWindowTransformer {
  public:
    bool allocatesOutputBuffer() const override {
        return false;
    }
    Render::SWindowTransformBuffer transform(Render::CRenderContext&, const Render::SWindowTransformBuffer& in, const Render::SWindowTransformContext&) override {
        return in;
    }

    int priority() const override {
        return 100;
    }

    bool active() const override {
        return m_active && g_systemScanoutBlocked;
    }

    bool blocksDirectScanout() const override {
        return m_active && g_systemScanoutBlocked;
    }

    void disable() {
        m_active = false;
    }

  private:
    bool m_active = true;
};

// Hyprland can remove inactive transformers before the next IPC request.
// Keep only weak references to their windows and look up the live transformer.
std::vector<PHLWINDOWREF> g_filteredWindows;
std::vector<PHLWINDOWREF> g_scanoutBlockedWindows;

PHLWINDOW findWindow(const std::string& selector) {
    if (selector == "active")
        return Desktop::focusState()->window();

    const auto LOW = toLower(selector);
    if (LOW.starts_with("0x")) {
        for (const auto& window : Desktop::windowState()->windows()) {
            if (!window)
                continue;
            const auto ADDRESS = std::format("0x{:x}", reinterpret_cast<uintptr_t>(window.get()));
            if (ADDRESS == LOW)
                return window;
        }
    }
    PHLWINDOW  contains = nullptr;
    for (const auto& window : Desktop::windowState()->windows()) {
        if (!window)
            continue;
        const auto APPID = toLower(window->metadata().appID());
        const auto TITLE = toLower(window->metadata().title());
        if (APPID == LOW || TITLE == LOW)
            return window;
        if (!contains && (APPID.contains(LOW) || TITLE.contains(LOW)))
            contains = window;
    }
    return contains;
}

void clearStates() {
    for (const auto& window : g_filteredWindows) {
        if (const auto WINDOW = window.lock()) {
            const auto& transformers = WINDOW->effects().transformers();
            if (auto* transformer = transformers->get<CLumenTransformer>()) {
                transformer->disable();
                transformers->removeInactive();
                g_pHyprRenderer->damageWindow(WINDOW, true);
            }
        }
    }
    g_filteredWindows.clear();
}

void removeStateForWindow(PHLWINDOW window) {
    const auto& transformers = window->effects().transformers();
    if (auto* transformer = transformers->get<CLumenTransformer>()) {
        transformer->disable();
        transformers->removeInactive();
        g_pHyprRenderer->damageWindow(window, true);
    }
    std::erase_if(g_filteredWindows, [&](const PHLWINDOWREF& entry) {
        const auto TARGET = entry.lock();
        return !TARGET || TARGET == window || !TARGET->effects().transformers()->get<CLumenTransformer>();
    });
}

bool parseFloatToken(const std::string& token, float& out) {
    try {
        size_t      consumed = 0;
        const float VALUE    = std::stof(token, &consumed);
        if (consumed != token.size() || !std::isfinite(VALUE))
            return false;
        out = VALUE;
        return true;
    } catch (...) {
        return false;
    }
}

bool parseFilterParams(const std::vector<std::string>& tokens, size_t offset, SFilterParams& out) {
    if (tokens.size() < offset + 4)
        return false;
    SFilterParams parsed;
    if (!parseFloatToken(tokens[offset], parsed.brightness) || !parseFloatToken(tokens[offset + 1], parsed.contrast) ||
        !parseFloatToken(tokens[offset + 2], parsed.saturation) || !parseFloatToken(tokens[offset + 3], parsed.temperature))
        return false;
    if (!validFilterParams(parsed))
        return false;
    out = parsed;
    return true;
}

std::string formatFilterParams(const SFilterParams& params) {
    return std::format("{:.2f} {:.2f} {:.2f} {:.2f}", params.brightness, params.contrast, params.saturation, params.temperature);
}

constexpr int MAX_SYSTEM_RECTS = 32;

struct SSystemSnapshot {
    bool         active    = false;
    bool         confirmed = true;
    std::string  preset;
    SFilterParams params;
};

struct SSystemState {
    bool                            active    = false;
    bool                            confirmed = true;
    std::string                     preset;
    SFilterParams                   params;
    std::optional<SSystemSnapshot>  previous;
    SP<CEventLoopTimer>             timer;
    SP<CShader>                     shader;
    SP<CShader>                     nativeScreenShader;
    std::string                     shaderPreset;
    GLint                           brightnessLocation   = -1;
    GLint                           contrastLocation     = -1;
    GLint                           saturationLocation   = -1;
    GLint                           temperatureLocation  = -1;
    GLint                           rectsLocation        = -1;
    GLint                           rectMetaLocation     = -1;
    GLint                           rectCountLocation    = -1;
};

SSystemState        g_system;
CHyprSignalListener g_systemRenderListener;
CHyprSignalListener g_scanoutListener;
uint64_t            g_systemStageCount = 0;
std::string         g_systemDebug      = "init";

bool systemHasEffect() {
    return g_system.active && !g_system.preset.empty() && g_system.preset != "neutral" &&
        (g_system.preset != "custom" || !(g_system.params == SFilterParams{}));
}

void systemRemoveScanoutBlockers() {
    for (const auto& reference : g_scanoutBlockedWindows) {
        if (const auto WINDOW = reference.lock()) {
            const auto& transformers = WINDOW->effects().transformers();
            if (auto* blocker = transformers->get<CLumenDirectScanoutBlocker>()) {
                blocker->disable();
                transformers->removeInactive();
            }
        }
    }
    g_scanoutBlockedWindows.clear();
}

void systemSyncScanoutBlockers() {
    if (!g_systemScanoutBlocked) {
        systemRemoveScanoutBlockers();
        return;
    }

    std::vector<PHLWINDOW> solitary;
    for (const auto& monitor : State::monitorState()->monitors()) {
        if (!monitor)
            continue;
        if (const auto WINDOW = monitor->m_solitaryClient.lock())
            solitary.emplace_back(WINDOW);
    }

    // A window that left fullscreen, closed, or gained its own filter no longer
    // needs the blocker; remove it immediately to avoid an unnecessary pass.
    for (auto it = g_scanoutBlockedWindows.begin(); it != g_scanoutBlockedWindows.end();) {
        const auto WINDOW = it->lock();
        const auto* OWN = WINDOW ? WINDOW->effects().transformers()->get<CLumenTransformer>() : nullptr;
        const bool KEEP = WINDOW && !(OWN && OWN->active()) &&
            std::ranges::any_of(solitary, [&](const auto& candidate) { return candidate == WINDOW; });
        if (KEEP) {
            ++it;
            continue;
        }
        if (WINDOW) {
            const auto& transformers = WINDOW->effects().transformers();
            if (auto* blocker = transformers->get<CLumenDirectScanoutBlocker>()) {
                blocker->disable();
                transformers->removeInactive();
            }
        }
        it = g_scanoutBlockedWindows.erase(it);
    }

    for (const auto& WINDOW : solitary) {
        const auto& transformers = WINDOW->effects().transformers();
        const auto* OWN = transformers->get<CLumenTransformer>();
        if ((OWN && OWN->active()) || transformers->get<CLumenDirectScanoutBlocker>())
            continue;
        if (transformers->emplace<CLumenDirectScanoutBlocker>())
            g_scanoutBlockedWindows.emplace_back(WINDOW);
    }
}

void systemDamageAll() {
    for (const auto& monitor : State::monitorState()->monitors()) {
        if (monitor)
            g_pHyprRenderer->damageMonitor(monitor);
    }
}

void systemRestorePrevious() {
    if (!g_system.previous)
        return;

    auto previous = std::move(*g_system.previous);
    g_system.previous.reset();
    g_system.active    = previous.active;
    g_system.confirmed = previous.confirmed;
    g_system.preset    = std::move(previous.preset);
    g_system.params    = previous.params;

    g_systemScanoutBlocked = systemHasEffect();
    systemSyncScanoutBlockers();
    systemDamageAll();
}

void systemStartTrial(int trialSeconds) {
    unregisterTimer(g_system.timer);
    const int SECONDS = std::clamp(trialSeconds, 1, MAX_TRIAL_SECONDS);
    g_system.timer        = Hyprutils::Memory::makeShared<CEventLoopTimer>(
        std::chrono::milliseconds(static_cast<int64_t>(SECONDS) * 1000),
        // Hyprland disarms the timer before invoking the callback.
        [](SP<CEventLoopTimer>, void*) { systemRestorePrevious(); },
        nullptr);
    g_pEventLoopManager->addTimer(g_system.timer);
}

void systemApply(const std::string& preset, const SFilterParams& params, int trialSeconds, bool confirmNow) {
    if (!findFilterShader(preset))
        return;

    // Keep the pre-trial state until the trial is confirmed or expires, also
    // when the panel applies a different preset during the same trial.
    if (!confirmNow && !g_system.previous)
        g_system.previous = SSystemSnapshot{g_system.active, g_system.confirmed, g_system.preset, g_system.params};

    g_system.active    = true;
    g_system.confirmed = confirmNow;
    g_system.preset    = preset;
    g_system.params    = params;
    if (confirmNow) {
        g_system.previous.reset();
        unregisterTimer(g_system.timer);
    } else {
        systemStartTrial(trialSeconds);
    }
    g_systemScanoutBlocked = systemHasEffect();
    systemSyncScanoutBlockers();
    systemDamageAll();
}

void systemConfirm() {
    if (!g_system.active)
        return;
    g_system.confirmed = true;
    g_system.previous.reset();
    unregisterTimer(g_system.timer);
    g_systemScanoutBlocked = systemHasEffect();
    systemSyncScanoutBlockers();
}

void systemOff() {
    if (!g_system.active)
        return;
    g_system.active    = false;
    g_system.confirmed = true;
    g_system.previous.reset();
    unregisterTimer(g_system.timer);
    g_systemScanoutBlocked = false;
    systemSyncScanoutBlockers();
    systemDamageAll();
}

void systemClear() {
    g_system.active    = false;
    g_system.confirmed = true;
    g_system.preset.clear();
    g_system.params = SFilterParams{};
    g_system.previous.reset();
    unregisterTimer(g_system.timer);
    g_systemScanoutBlocked = false;
    systemSyncScanoutBlockers();
    systemDamageAll();
}

std::string systemStatusLine() {
    int64_t remainingMs = 0;
    if (g_system.timer && g_system.timer->armed())
        remainingMs = std::max<int64_t>(1, static_cast<int64_t>(g_system.timer->leftUs() / 1000.F));
    const auto& PARAMS = g_system.params;
    const auto  SERIALIZED = g_system.preset == "custom" ? std::format("{} {} {} {}", PARAMS.brightness, PARAMS.contrast, PARAMS.saturation, PARAMS.temperature)
                                                        : std::string{};
    return std::format("lumen-system\t{}\t{}\t{}\t{}\t{}\n", g_system.active ? 1 : 0, g_system.confirmed ? 1 : 0, g_system.preset, SERIALIZED, remainingMs);
}

bool systemCompileShader() {
    const auto FILTER = findFilterShader(g_system.preset);
    if (!FILTER)
        return false;

    auto shader = Hyprutils::Memory::makeShared<CShader>();
    if (!shader->createProgram(Render::GL::g_pHyprOpenGL->m_shaders->TEXVERTSRC320, buildScreenFragmentShader(*FILTER), true, false))
        return false;

    g_system.shader              = shader;
    const auto PROGRAM           = shader->program();
    g_system.brightnessLocation  = glGetUniformLocation(PROGRAM, "lumenBrightness");
    g_system.contrastLocation    = glGetUniformLocation(PROGRAM, "lumenContrast");
    g_system.saturationLocation  = glGetUniformLocation(PROGRAM, "lumenSaturation");
    g_system.temperatureLocation = glGetUniformLocation(PROGRAM, "lumenTemperature");
    g_system.rectsLocation       = glGetUniformLocation(PROGRAM, "lumenRects[0]");
    g_system.rectMetaLocation    = glGetUniformLocation(PROGRAM, "lumenRectMeta[0]");
    g_system.rectCountLocation   = glGetUniformLocation(PROGRAM, "lumenRectCount");
    g_systemDebug                 = "compile ok";
    return true;
}

void systemEndScreenPass() {
    if (!g_system.nativeScreenShader)
        return;

    auto& screenShader = Render::GL::g_pHyprOpenGL->m_finalScreenShader;
    if (screenShader == g_system.shader)
        screenShader = g_system.nativeScreenShader;
    g_system.nativeScreenShader.reset();
}

CSurfacePassElement* mainSurface(IPassElement& element) {
    if (element.type() != EK_SURFACE)
        return nullptr;
    auto& surface = static_cast<CSurfacePassElement&>(element);
    return surface.m_data.mainSurface ? &surface : nullptr;
}

CSurfacePassElement* maskSurface(IPassElement& element) {
    if (element.type() != EK_TRANSFORMED_WINDOW)
        return mainSurface(element);

    // A window with its own filter has its main surface in a nested pass.
    const auto& pass = static_cast<CTransformedWindowPassElement&>(element).m_data.pass;
    for (const auto& entry : pass->m_passElements) {
        if (auto* surface = mainSurface(*entry.element))
            return surface;
    }
    return nullptr;
}

void systemBeginScreenPass(PHLMONITOR monitor, Render::CRenderContext& ctx) {
    ++g_systemStageCount;
    if (!monitor) {
        g_systemDebug = "no monitor";
        return;
    }

    g_systemScanoutBlocked = systemHasEffect();
    systemSyncScanoutBlockers();

    if (!g_systemScanoutBlocked) {
        g_systemDebug = "inactive";
        return;
    }

    if (!g_system.shader || g_system.shader->program() < 1 || g_system.shaderPreset != g_system.preset) {
        if (g_system.shader) {
            Render::GL::g_pHyprOpenGL->makeEGLCurrent();
            g_system.shader->destroy();
            g_system.shader.reset();
        }
        if (!systemCompileShader()) {
            g_systemDebug = "compile failed";
            return;
        }
        g_system.shaderPreset = g_system.preset;
        g_systemDebug = "compiled";
    }

    // Hyprland reloads its shader into this slot at the start of rendering.
    // Borrow it only for this pass so a reload can never mutate Lumen's shader.
    auto& screenShader = Render::GL::g_pHyprOpenGL->m_finalScreenShader;
    g_system.nativeScreenShader = screenShader;
    screenShader = g_system.shader;
    Render::GL::g_pHyprOpenGL->useShader(g_system.shader);

    if (g_system.brightnessLocation >= 0)
        glUniform1f(g_system.brightnessLocation, g_system.params.brightness);
    if (g_system.contrastLocation >= 0)
        glUniform1f(g_system.contrastLocation, g_system.params.contrast);
    if (g_system.saturationLocation >= 0)
        glUniform1f(g_system.saturationLocation, g_system.params.saturation);
    if (g_system.temperatureLocation >= 0)
        glUniform1f(g_system.temperatureLocation, g_system.params.temperature);

    std::array<GLfloat, MAX_SYSTEM_RECTS * 4> rects{};
    std::array<GLfloat, MAX_SYSTEM_RECTS * 4> meta{};
    int                                       count = 0;

    // Hyprland builds the pass back-to-front, including floating and layer-shell
    // surfaces. The first matching rectangle in the shader must be on top.
    const auto& elements = ctx.m_pass.m_passElements;
    for (auto it = elements.rbegin(); it != elements.rend() && count < MAX_SYSTEM_RECTS; ++it) {
        auto* surface = maskSurface(*it->element);
        if (!surface)
            continue;
        const auto& data = surface->m_data;
        const auto  BOX  = surface->getTexBox().scale(monitor->m_scale).round();
        if (BOX.width <= 0 || BOX.height <= 0 || BOX.x + BOX.width <= 0 || BOX.y + BOX.height <= 0 || BOX.x >= monitor->m_transformedSize.x ||
            BOX.y >= monitor->m_transformedSize.y)
            continue;

        const auto* transformer = data.pWindow ? data.pWindow->effects().transformers()->get<CLumenTransformer>() : nullptr;
        const double RADIUS = data.dontRound ? 0.0 : std::clamp<double>(data.rounding, 0, std::min(BOX.width, BOX.height) * 0.5);
        rects[count * 4 + 0] = static_cast<GLfloat>(BOX.x);
        rects[count * 4 + 1] = static_cast<GLfloat>(BOX.y);
        rects[count * 4 + 2] = static_cast<GLfloat>(BOX.width);
        rects[count * 4 + 3] = static_cast<GLfloat>(BOX.height);
        meta[count * 4 + 0]  = static_cast<GLfloat>(RADIUS);
        meta[count * 4 + 1]  = transformer && transformer->active() ? 1.F : 0.F;
        ++count;
    }

    if (g_system.rectsLocation >= 0 && count > 0)
        glUniform4fv(g_system.rectsLocation, count, rects.data());
    if (g_system.rectMetaLocation >= 0 && count > 0)
        glUniform4fv(g_system.rectMetaLocation, count, meta.data());
    if (g_system.rectCountLocation >= 0)
        glUniform1i(g_system.rectCountLocation, count);
}

IPC::Socket1::SResponse handleLumen(const IPC::Socket1::SRequest& request) {
    std::istringstream        stream(request.command);
    std::vector<std::string>  tokens;
    std::string               token;
    while (stream >> token)
        tokens.emplace_back(token);

    if (tokens.size() < 2)
        return IPC::Socket1::SResponse("lumen: usage: lumen set <selector> <preset> [trial] [b c s t] | params <selector> <b> <c> <s> <t> [trial] | confirm | clear\n");

    const auto& ACTION = tokens[1];

    if (ACTION == "system") {
        if (tokens.size() < 3)
            return IPC::Socket1::SResponse("lumen: system usage: status | screen-shader | set <preset> [trial] [b c s t] | params <b> <c> <s> <t> [trial] | confirm | revert | on [trial] | off | clear | toggle [trial]\n");

        const auto& SUB = tokens[2];

        if (SUB == "screen-shader") {
            static auto PSCREEN = CConfigValue<std::string>("decoration:screen_shader");
            const auto& PATH = *PSCREEN;
            if (PATH.empty() || PATH == STRVAL_EMPTY)
                return IPC::Socket1::SResponse("lumen-screen-shader\t");
            return IPC::Socket1::SResponse(std::format("lumen-screen-shader\t{}", absolutePath(PATH, Config::mgr()->getMainConfigPath())));
        }

        // IPC can run before the timer callback even after its deadline.
        if (g_system.timer && g_system.timer->passed()) {
            unregisterTimer(g_system.timer);
            systemRestorePrevious();
        }

        if (SUB == "status")
            return IPC::Socket1::SResponse(systemStatusLine());

        if (SUB == "debug") {
            const auto SHADER_PROGRAM = g_system.shader ? g_system.shader->program() : 0U;
            const auto FINAL_PROGRAM  = Render::GL::g_pHyprOpenGL->m_finalScreenShader ? Render::GL::g_pHyprOpenGL->m_finalScreenShader->program() : 0U;
            return IPC::Socket1::SResponse(std::format("lumen-system-debug\t{}\t{}\t{}\t{}\t{}\t{}\n", g_systemStageCount, SHADER_PROGRAM, FINAL_PROGRAM, g_systemDebug,
                                                       g_system.active ? 1 : 0, g_scanoutBlockedWindows.size()));
        }

        if (SUB == "confirm") {
            if (!g_system.previous)
                return IPC::Socket1::SResponse("lumen: no pending system trial\n");
            systemConfirm();
            return IPC::Socket1::SResponse("lumen: system confirmed\n");
        }

        if (SUB == "off") {
            systemOff();
            return IPC::Socket1::SResponse("lumen: system off\n");
        }

        if (SUB == "revert") {
            unregisterTimer(g_system.timer);
            systemRestorePrevious();
            return IPC::Socket1::SResponse("lumen: system reverted\n");
        }

        if (SUB == "clear") {
            systemClear();
            return IPC::Socket1::SResponse("lumen: system cleared\n");
        }

        if (SUB == "on" || SUB == "toggle") {
            if (SUB == "toggle" && g_system.active) {
                systemOff();
                return IPC::Socket1::SResponse("lumen: system off\n");
            }
            if (g_system.preset.empty())
                return IPC::Socket1::SResponse("lumen: system has no saved preset\n");
            int trialSeconds = 0;
            if (tokens.size() >= 4) {
                try {
                    trialSeconds = std::stoi(tokens[3]);
                } catch (...) {
                    return IPC::Socket1::SResponse("lumen: invalid trial seconds\n");
                }
            }
            systemApply(g_system.preset, g_system.params, trialSeconds, trialSeconds <= 0);
            return IPC::Socket1::SResponse("lumen: system on\n");
        }

        if (SUB == "params") {
            if (tokens.size() < 7)
                return IPC::Socket1::SResponse("lumen: system usage: params <b> <c> <s> <t> [trial]\n");
            SFilterParams params;
            if (!parseFilterParams(tokens, 3, params))
                return IPC::Socket1::SResponse("lumen: invalid filter parameters\n");
            int trialSeconds = 0;
            if (tokens.size() >= 8) {
                try {
                    trialSeconds = std::stoi(tokens[7]);
                } catch (...) {
                    return IPC::Socket1::SResponse("lumen: invalid trial seconds\n");
                }
            }
            if (!g_system.previous || trialSeconds > 0) {
                systemApply("custom", params, trialSeconds <= 0 ? DEFAULT_TRIAL_SECONDS : trialSeconds, false);
            } else {
                g_system.preset = "custom";
                g_system.params = params;
                g_systemScanoutBlocked = systemHasEffect();
                systemSyncScanoutBlockers();
                systemDamageAll();
            }
            return IPC::Socket1::SResponse("lumen: system params updated\n");
        }

        if (SUB != "set")
            return IPC::Socket1::SResponse("lumen: unknown system action\n");

        if (tokens.size() < 4)
            return IPC::Socket1::SResponse("lumen: system usage: set <preset> [trial] [b c s t]\n");

        const auto PRESET = toLower(tokens[3]);
        if (!findFilterShader(PRESET))
            return IPC::Socket1::SResponse("lumen: unknown preset\n");

        int trialSeconds = DEFAULT_TRIAL_SECONDS;
        if (tokens.size() >= 5) {
            try {
                trialSeconds = std::stoi(tokens[4]);
            } catch (...) {
                return IPC::Socket1::SResponse("lumen: invalid trial seconds\n");
            }
        }

        SFilterParams params;
        if (PRESET == "custom" && tokens.size() > 5 && !parseFilterParams(tokens, 5, params))
            return IPC::Socket1::SResponse("lumen: invalid filter parameters\n");

        systemApply(PRESET, params, trialSeconds, trialSeconds <= 0);
        return IPC::Socket1::SResponse("lumen: system filter applied\n");
    }

    if (ACTION == "clear") {
        if (tokens.size() >= 3) {
            const auto WINDOW = findWindow(tokens[2]);
            if (!WINDOW)
                return IPC::Socket1::SResponse("lumen: window not found\n");
            removeStateForWindow(WINDOW);
            return IPC::Socket1::SResponse("lumen: cleared\n");
        }
        clearStates();
        return IPC::Socket1::SResponse("lumen: cleared\n");
    }

    if (ACTION == "confirm") {
        if (tokens.size() >= 3) {
            const auto WINDOW = findWindow(tokens[2]);
            auto* transformer = WINDOW ? WINDOW->effects().transformers()->get<CLumenTransformer>() : nullptr;
            if (!transformer || !transformer->active())
                return IPC::Socket1::SResponse("lumen: no active filter for window\n");
            transformer->confirm();
            return IPC::Socket1::SResponse("lumen: confirmed\n");
        }
        for (const auto& window : g_filteredWindows) {
            if (const auto WINDOW = window.lock()) {
                if (auto* transformer = WINDOW->effects().transformers()->get<CLumenTransformer>())
                    transformer->confirm();
            }
        }
        return IPC::Socket1::SResponse("lumen: confirmed\n");
    }

    if (ACTION == "presets") {
        std::string result;
        for (const auto NAME : filterShaderNames()) {
            result += NAME;
            result += '\n';
        }
        return IPC::Socket1::SResponse(result.empty() ? "lumen: no presets\n" : result);
    }

    if (ACTION == "list") {
        std::string result;
        for (auto it = g_filteredWindows.begin(); it != g_filteredWindows.end();) {
            const auto WINDOW = it->lock();
            const auto* transformer = WINDOW ? WINDOW->effects().transformers()->get<CLumenTransformer>() : nullptr;
            if (!transformer || !transformer->active()) {
                if (WINDOW)
                    WINDOW->effects().transformers()->removeInactive();
                it = g_filteredWindows.erase(it);
                continue;
            }
            const auto ADDRESS = std::format("0x{:x}", reinterpret_cast<uintptr_t>(WINDOW.get()));
            const auto& PRESET = transformer->preset();
            const auto PARAMS  = PRESET == "custom" ? formatFilterParams(transformer->params()) : std::string{};
            result += ADDRESS + "\t" + WINDOW->metadata().appID() + "\t" + WINDOW->metadata().title() + "\t" + PRESET + "\t" + PARAMS + "\tactive\n";
            ++it;
        }
        return IPC::Socket1::SResponse(result.empty() ? "lumen: no active filters\n" : result);
    }

    if (ACTION == "params") {
        if (tokens.size() < 7)
            return IPC::Socket1::SResponse("lumen: usage: lumen params <selector> <brightness> <contrast> <saturation> <temperature> [trial]\n");

        SFilterParams params;
        if (!parseFilterParams(tokens, 3, params))
            return IPC::Socket1::SResponse("lumen: invalid filter parameters\n");

        int trialSeconds = 0;
        if (tokens.size() >= 8) {
            try {
                trialSeconds = std::stoi(tokens[7]);
            } catch (...) {
                return IPC::Socket1::SResponse("lumen: invalid trial seconds\n");
            }
        }

        const auto WINDOW = findWindow(tokens[2]);
        if (!WINDOW)
            return IPC::Socket1::SResponse("lumen: window not found\n");

        if (auto* transformer = WINDOW->effects().transformers()->get<CLumenTransformer>(); transformer && transformer->active()) {
            transformer->updateParams(params, trialSeconds);
            return IPC::Socket1::SResponse("lumen: params updated\n");
        }

        return IPC::Socket1::SResponse("lumen: no active filter for window\n");
    }

    if (ACTION != "set")
        return IPC::Socket1::SResponse("lumen: unknown action\n");

    if (tokens.size() < 4)
        return IPC::Socket1::SResponse("lumen: usage: lumen set <selector> <preset> [trial] [b c s t]\n");

    const auto& SELECTOR = tokens[2];
    const auto  PRESET   = toLower(tokens[3]);
    if (!findFilterShader(PRESET))
        return IPC::Socket1::SResponse("lumen: unknown preset\n");

    int trialSeconds = DEFAULT_TRIAL_SECONDS;
    if (tokens.size() >= 5) {
        try {
            trialSeconds = std::stoi(tokens[4]);
        } catch (...) {
            return IPC::Socket1::SResponse("lumen: invalid trial seconds\n");
        }
    }

    SFilterParams params;
    if (PRESET == "custom" && tokens.size() > 5 && !parseFilterParams(tokens, 5, params))
        return IPC::Socket1::SResponse("lumen: invalid filter parameters\n");

    const auto WINDOW = findWindow(SELECTOR);
    if (!WINDOW)
        return IPC::Socket1::SResponse("lumen: window not found\n");

    removeStateForWindow(WINDOW);

    if (g_filteredWindows.size() >= MAX_STATES)
        return IPC::Socket1::SResponse("lumen: too many active filters\n");

    auto* transformer = WINDOW->effects().transformers()->emplace<CLumenTransformer>(WINDOW, PRESET, trialSeconds, params);
    if (!transformer)
        return IPC::Socket1::SResponse("lumen: failed to attach transformer\n");

    g_filteredWindows.emplace_back(WINDOW);
    g_pHyprRenderer->damageWindow(WINDOW, true);
    return IPC::Socket1::SResponse("lumen: filter applied\n");
}

} // namespace

SP<IPC::Socket1::SCommand> g_lumenCommand;

APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    PHANDLE = handle;

    g_lumenCommand = HyprlandAPI::registerHyprCtlCommand(
        PHANDLE, IPC::Socket1::SCommand{
                     .name    = "lumen",
                     .match   = IPC::Socket1::COMMAND_MATCH_PREFIX,
                     .handler = handleLumen,
                 });

    if (!g_lumenCommand)
        return PLUGIN_DESCRIPTION_INFO{"lumen-hyprland", "Failed to register lumen command", "dan", "0.1"};

    g_systemRenderListener = Event::bus()->m_events.render.stage.listen([](Event::SRenderStageEvent event) {
        if (event.stage == RENDER_LAST_MOMENT && event.context)
            systemBeginScreenPass(event.monitor, event.context->get());
        else if (event.stage == RENDER_POST)
            systemEndScreenPass();
    });
    // preChecks runs after solitary selection but before the direct-scanout early return.
    g_scanoutListener = Event::bus()->m_events.render.preChecks.listen([](PHLMONITOR) {
        systemSyncScanoutBlockers();
    });

    return PLUGIN_DESCRIPTION_INFO{"lumen-hyprland", "Per-window visual filters", "dan", "0.1"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    // Stop callbacks before tearing down state: a render stage must never run
    // against a partially unloaded plugin.
    g_systemRenderListener.reset();
    g_scanoutListener.reset();
    systemEndScreenPass();
    g_systemScanoutBlocked = false;
    systemRemoveScanoutBlockers();
    unregisterTimer(g_system.timer);
    clearStates();

    if (g_system.shader) {
        Render::GL::g_pHyprOpenGL->makeEGLCurrent();
        g_system.shader.reset();
    }
    if (g_system.active)
        systemDamageAll();

    if (g_lumenCommand) {
        HyprlandAPI::unregisterHyprCtlCommand(PHANDLE, g_lumenCommand);
        g_lumenCommand.reset();
    }
}
