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
#include <hyprland/src/config/ConfigValue.hpp>
#include <hyprland/src/event/EventBus.hpp>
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

class CLumenTransformer : public Render::IWindowTransformer {
  public:
    CLumenTransformer(PHLWINDOWREF window, std::string preset, int trialSeconds, SFilterParams params) :
        m_window(window), m_preset(std::move(preset)), m_params(params), m_confirmed(trialSeconds <= 0) {
        startTrial(trialSeconds);
    }

    ~CLumenTransformer() override {
        if (m_expiryTimer) {
            m_expiryTimer->updateTimeout(std::nullopt);
            m_expiryTimer.reset();
        }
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
        if (m_expiryTimer) {
            m_expiryTimer->updateTimeout(std::nullopt);
            m_expiryTimer.reset();
        }
    }

    void disable() {
        m_active = false;
    }

    // Updates the manual parameters in place. A positive trial restarts the
    // countdown; without one the timer keeps running, but a keepalive restarts
    // it near expiry so a long slider drag never removes the filter visibly.
    void updateParams(const SFilterParams& params, int trialSeconds) {
        m_params = params;
        if (!m_confirmed) {
            if (trialSeconds > 0) {
                startTrial(trialSeconds);
            } else if (m_expiryTimer && m_expiryTimer->armed() && m_expiryTimer->leftUs() < TRIAL_KEEPALIVE_US) {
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
        if (m_expiryTimer) {
            m_expiryTimer->updateTimeout(std::nullopt);
            m_expiryTimer.reset();
        }

        const int seconds = std::clamp(trialSeconds, 0, MAX_TRIAL_SECONDS);
        if (m_confirmed || seconds <= 0)
            return;

        m_trialSeconds = seconds;
        m_expiryTimer  = Hyprutils::Memory::makeShared<CEventLoopTimer>(
            std::chrono::milliseconds(static_cast<int64_t>(seconds) * 1000),
            [this](SP<CEventLoopTimer> timer, void*) {
                if (!m_confirmed) {
                    m_active = false;
                    if (const auto WINDOW = m_window.lock())
                        g_pHyprRenderer->damageWindow(WINDOW, true);
                }
                timer->updateTimeout(std::nullopt);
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

struct SLumenState {
    PHLWINDOWREF        window;
    CLumenTransformer* transformer = nullptr;
    std::string         preset;
};

std::vector<SLumenState> g_states;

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
    for (auto& state : g_states) {
        if (state.transformer)
            state.transformer->disable();
        if (const auto WINDOW = state.window.lock()) {
            WINDOW->effects().transformers()->removeInactive();
            g_pHyprRenderer->damageWindow(WINDOW, true);
        }
    }
    g_states.clear();
}

void removeStateForWindow(PHLWINDOW window) {
    std::erase_if(g_states, [&](SLumenState& state) {
        const auto TARGET = state.window.lock();
        if (!TARGET)
            return true;
        if (TARGET != window)
            return false;
        if (state.transformer)
            state.transformer->disable();
        TARGET->effects().transformers()->removeInactive();
        g_pHyprRenderer->damageWindow(TARGET, true);
        return true;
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
    int                             trialSeconds = 0;
    SP<CEventLoopTimer>             timer;
    SP<CShader>                     shader;
    std::string                     shaderPreset;
    std::string                     savedScreenShaderPath;
    bool                            hasSavedScreenShader = false;
    bool                            restoreScreenShader  = false;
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
uint64_t            g_systemStageCount = 0;
std::string         g_systemDebug      = "init";

void systemDamageAll() {
    for (const auto& monitor : State::monitorState()->monitors()) {
        if (monitor)
            g_pHyprRenderer->damageMonitor(monitor);
    }
}

void systemCancelTimer() {
    if (g_system.timer) {
        g_system.timer->updateTimeout(std::nullopt);
        g_system.timer.reset();
    }
}

bool windowHasOwnFilter(PHLWINDOW window) {
    for (const auto& state : g_states) {
        if (state.window.lock() == window && state.transformer && state.transformer->active())
            return true;
    }
    return false;
}

void systemRestorePrevious(bool cancelTimer = true) {
    if (cancelTimer)
        systemCancelTimer();
    else if (g_system.timer)
        g_system.timer->updateTimeout(std::nullopt);
    if (g_system.previous) {
        const auto PREVIOUS = *g_system.previous;
        g_system.previous.reset();
        g_system.active    = PREVIOUS.active;
        g_system.confirmed = PREVIOUS.confirmed;
        g_system.preset    = PREVIOUS.preset;
        g_system.params    = PREVIOUS.params;
    } else {
        g_system.active    = false;
        g_system.confirmed = true;
    }

    g_system.shaderPreset.clear();
    g_system.restoreScreenShader = !g_system.active;
    systemDamageAll();
}

void systemStartTrial(int trialSeconds) {
    systemCancelTimer();
    if (g_system.confirmed)
        return;

    const int SECONDS = std::clamp(trialSeconds, 0, MAX_TRIAL_SECONDS);
    if (SECONDS <= 0)
        return;

    g_system.trialSeconds = SECONDS;
    g_system.timer        = Hyprutils::Memory::makeShared<CEventLoopTimer>(
        std::chrono::milliseconds(static_cast<int64_t>(SECONDS) * 1000),
        [](SP<CEventLoopTimer> timer, void*) {
            if (!g_system.active || g_system.confirmed) {
                timer->updateTimeout(std::nullopt);
                return;
            }
            systemRestorePrevious(false);
            timer->updateTimeout(std::nullopt);
        },
        nullptr);
    g_pEventLoopManager->addTimer(g_system.timer);
}

void systemApply(const std::string& preset, const SFilterParams& params, int trialSeconds, bool confirmNow) {
    if (!findFilterShader(preset))
        return;

    // Keep the pre-trial state until the trial is confirmed or expires, also
    // when the panel applies a different preset during the same trial.
    if (!g_system.active || g_system.confirmed) {
        g_system.previous = SSystemSnapshot{g_system.active, g_system.confirmed, g_system.preset, g_system.params};
        if (!g_system.active) {
            static auto PSCREEN = CConfigValue<std::string>("decoration:screen_shader");
            g_system.savedScreenShaderPath = *PSCREEN;
            g_system.hasSavedScreenShader  = true;
        }
    }

    if (g_system.preset != preset)
        g_system.shaderPreset.clear();

    g_system.active               = true;
    g_system.confirmed            = confirmNow;
    g_system.preset               = preset;
    g_system.params               = params;
    g_system.restoreScreenShader  = false;
    systemCancelTimer();
    if (!confirmNow)
        systemStartTrial(trialSeconds);
    systemDamageAll();
}

void systemConfirm() {
    if (!g_system.active)
        return;
    g_system.confirmed = true;
    g_system.previous.reset();
    systemCancelTimer();
}

void systemOff() {
    if (!g_system.active)
        return;
    g_system.active    = false;
    g_system.confirmed = true;
    g_system.previous.reset();
    g_system.shaderPreset.clear();
    g_system.restoreScreenShader = true;
    systemCancelTimer();
    systemDamageAll();
}

void systemClear() {
    g_system.active    = false;
    g_system.confirmed = true;
    g_system.preset.clear();
    g_system.params = SFilterParams{};
    g_system.previous.reset();
    g_system.shaderPreset.clear();
    g_system.restoreScreenShader = true;
    systemCancelTimer();
    systemDamageAll();
}

std::string systemStatusLine() {
    int64_t remainingMs = 0;
    if (g_system.active && !g_system.confirmed && g_system.timer)
        remainingMs = std::max<int64_t>(0, static_cast<int64_t>(g_system.timer->leftUs() / 1000.F));
    const auto PARAMS = g_system.preset == "custom" ? formatFilterParams(g_system.params) : std::string{};
    return std::format("lumen-system\t{}\t{}\t{}\t{}\t{}\n", g_system.active ? 1 : 0, g_system.confirmed ? 1 : 0, g_system.preset, PARAMS, remainingMs);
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

void systemRenderStage(PHLMONITOR monitor) {
    ++g_systemStageCount;
    if (!monitor) {
        g_systemDebug = "no monitor";
        return;
    }

    if (g_system.restoreScreenShader) {
        Render::GL::g_pHyprOpenGL->makeEGLCurrent();
        Render::GL::g_pHyprOpenGL->applyScreenShader(g_system.savedScreenShaderPath);
        g_system.shader.reset();
        g_system.shaderPreset.clear();
        g_system.restoreScreenShader = false;
        g_systemDebug = "restored";
    }

    if (!g_system.active) {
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

    Render::GL::g_pHyprOpenGL->m_finalScreenShader = g_system.shader;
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

    const auto WINDOWS = Desktop::windowState()->windows();
    const auto SCALE   = static_cast<double>(monitor->m_scale);
    const auto ACTIVE  = monitor->m_activeWorkspace;
    const auto SPECIAL = monitor->m_activeSpecialWorkspace;

    // Top-to-bottom: the last window in the vector is the topmost one.
    for (auto it = WINDOWS.rbegin(); it != WINDOWS.rend() && count < MAX_SYSTEM_RECTS; ++it) {
        const auto WINDOW = *it;
        if (!WINDOW || !WINDOW->mapped() || WINDOW->isHidden())
            continue;
        if (WINDOW->m_monitor.lock() != monitor)
            continue;
        if (WINDOW->m_workspace != ACTIVE && WINDOW->m_workspace != SPECIAL)
            continue;

        auto       box = WINDOW->layoutBox();
        if (box.width <= 0 || box.height <= 0)
            continue;
        const auto OFFSET = WINDOW->presentation().floatingOffset();

        double x = (box.x + OFFSET.x - monitor->m_position.x) * SCALE;
        double y = (box.y + OFFSET.y - monitor->m_position.y) * SCALE;
        double w = box.width * SCALE;
        double h = box.height * SCALE;

        const double LEFT   = std::max(0.0, x);
        const double TOP    = std::max(0.0, y);
        const double RIGHT  = std::min(static_cast<double>(monitor->m_transformedSize.x), x + w);
        const double BOTTOM = std::min(static_cast<double>(monitor->m_transformedSize.y), y + h);
        if (RIGHT <= LEFT || BOTTOM <= TOP)
            continue;

        const double RADIUS = std::clamp(WINDOW->presentation().rounding() * SCALE, 0.0, std::min(RIGHT - LEFT, BOTTOM - TOP) * 0.5);
        const bool   OWN    = windowHasOwnFilter(WINDOW);

        rects[count * 4 + 0] = static_cast<GLfloat>(LEFT);
        rects[count * 4 + 1] = static_cast<GLfloat>(TOP);
        rects[count * 4 + 2] = static_cast<GLfloat>(RIGHT - LEFT);
        rects[count * 4 + 3] = static_cast<GLfloat>(BOTTOM - TOP);
        meta[count * 4 + 0]  = static_cast<GLfloat>(RADIUS);
        meta[count * 4 + 1]  = OWN ? 1.F : 0.F;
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
            return IPC::Socket1::SResponse("lumen: system usage: status | set <preset> [trial] [b c s t] | params <b> <c> <s> <t> [trial] | confirm | on [trial] | off | clear | toggle [trial]\n");

        const auto& SUB = tokens[2];

        if (SUB == "status")
            return IPC::Socket1::SResponse(systemStatusLine());

        if (SUB == "debug") {
            const auto SHADER_PROGRAM = g_system.shader ? g_system.shader->program() : 0U;
            const auto FINAL_PROGRAM  = Render::GL::g_pHyprOpenGL->m_finalScreenShader ? Render::GL::g_pHyprOpenGL->m_finalScreenShader->program() : 0U;
            return IPC::Socket1::SResponse(std::format("lumen-system-debug\t{}\t{}\t{}\t{}\t{}\n", g_systemStageCount, SHADER_PROGRAM, FINAL_PROGRAM, g_systemDebug,
                                                       g_system.active ? 1 : 0));
        }

        if (SUB == "confirm") {
            systemConfirm();
            return IPC::Socket1::SResponse("lumen: system confirmed\n");
        }

        if (SUB == "off") {
            systemOff();
            return IPC::Socket1::SResponse("lumen: system off\n");
        }

        if (SUB == "revert") {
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
            if (!g_system.active) {
                systemApply("custom", params, trialSeconds <= 0 ? DEFAULT_TRIAL_SECONDS : trialSeconds, false);
            } else {
                if (g_system.confirmed)
                    g_system.previous = SSystemSnapshot{g_system.active, g_system.confirmed, g_system.preset, g_system.params};
                g_system.preset    = "custom";
                g_system.params    = params;
                g_system.confirmed = false;
                g_system.shaderPreset.clear();
                if (trialSeconds > 0)
                    systemStartTrial(trialSeconds);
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
        for (auto& state : g_states) {
            if (state.transformer)
                state.transformer->confirm();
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
        for (auto it = g_states.begin(); it != g_states.end();) {
            const auto WINDOW = it->window.lock();
            if (!WINDOW || !it->transformer || !it->transformer->active()) {
                if (WINDOW)
                    WINDOW->effects().transformers()->removeInactive();
                it = g_states.erase(it);
                continue;
            }
            const auto ADDRESS = std::format("0x{:x}", reinterpret_cast<uintptr_t>(WINDOW.get()));
            const auto PARAMS  = it->preset == "custom" ? formatFilterParams(it->transformer->params()) : std::string{};
            result += ADDRESS + "\t" + WINDOW->metadata().appID() + "\t" + WINDOW->metadata().title() + "\t" + it->preset + "\t" + PARAMS + "\tactive\n";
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

        for (auto& state : g_states) {
            if (state.window.lock() != WINDOW || !state.transformer || !state.transformer->active())
                continue;
            state.transformer->updateParams(params, trialSeconds);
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

    if (g_states.size() >= MAX_STATES)
        return IPC::Socket1::SResponse("lumen: too many active filters\n");

    removeStateForWindow(WINDOW);

    auto* transformer = WINDOW->effects().transformers()->emplace<CLumenTransformer>(WINDOW, PRESET, trialSeconds, params);
    if (!transformer)
        return IPC::Socket1::SResponse("lumen: failed to attach transformer\n");

    g_states.emplace_back(SLumenState{.window = WINDOW, .transformer = transformer, .preset = PRESET});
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
        if (event.stage == RENDER_LAST_MOMENT && event.monitor)
            systemRenderStage(event.monitor);
    });

    return PLUGIN_DESCRIPTION_INFO{"lumen-hyprland", "Per-window visual filters", "dan", "0.1"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    // Stop callbacks before tearing down state: a render stage must never run
    // against a partially unloaded plugin.
    g_systemRenderListener.reset();
    systemCancelTimer();
    clearStates();

    if (g_system.shader) {
        Render::GL::g_pHyprOpenGL->makeEGLCurrent();
        Render::GL::g_pHyprOpenGL->m_finalScreenShader = Hyprutils::Memory::makeShared<CShader>();
        g_system.shader.reset();
        g_pHyprRenderer->m_reloadScreenShader = true;
    }

    if (g_lumenCommand) {
        HyprlandAPI::unregisterHyprCtlCommand(PHANDLE, g_lumenCommand);
        g_lumenCommand.reset();
    }
}
