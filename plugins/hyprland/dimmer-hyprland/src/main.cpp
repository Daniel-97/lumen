//! Dimmer Switch Hyprland plugin.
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
#include <hyprland/src/managers/eventLoop/EventLoopManager.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopTimer.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>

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

constexpr int    DEFAULT_TRIAL_SECONDS = 15;
constexpr int    MAX_TRIAL_SECONDS     = 300;
constexpr size_t MAX_STATES            = 32;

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

class CDimmerTransformer : public Render::IWindowTransformer {
  public:
    CDimmerTransformer(PHLWINDOWREF window, std::string preset, int trialSeconds) :
        m_window(window), m_preset(std::move(preset)), m_confirmed(trialSeconds <= 0) {
        const int seconds = std::clamp(trialSeconds, 0, MAX_TRIAL_SECONDS);
        if (seconds <= 0)
            return;

        m_expiryTimer = Hyprutils::Memory::makeShared<CEventLoopTimer>(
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

    ~CDimmerTransformer() override {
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

        m_shader->setUniformFloat2(SHADER_WINDOW_TOP_LEFT, 0.F, 0.F);
        m_shader->setUniformFloat2(SHADER_WINDOW_BOTTOM_RIGHT, static_cast<GLfloat>(SIZE.x), static_cast<GLfloat>(SIZE.y));
        m_shader->setUniformFloat(SHADER_RADIUS, static_cast<GLfloat>(ROUNDING));
        m_shader->setUniformFloat(SHADER_ROUNDING_POWER, static_cast<GLfloat>(ROUNDING_POWER));

        const auto OLD_SHADER = Render::GL::g_pHyprOpenGL->m_finalScreenShader;
        const bool OLD_APPLY  = ctx.m_gl.applyFinalShader;
        Render::GL::g_pHyprOpenGL->m_finalScreenShader = m_shader;
        ctx.m_gl.applyFinalShader                      = true;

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

    const std::string& preset() const {
        return m_preset;
    }

  private:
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
        m_shader = shader;
        return true;
    }

    PHLWINDOWREF                             m_window;
    std::string                              m_preset;
    mutable bool                             m_active       = true;
    mutable bool                             m_confirmed    = false;
    SP<CEventLoopTimer>                      m_expiryTimer;
    SP<CShader>                              m_shader;
};

struct SDimmerState {
    PHLWINDOWREF       window;
    CDimmerTransformer* transformer = nullptr;
    std::string        preset;
};

std::vector<SDimmerState> g_states;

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
    std::erase_if(g_states, [&](SDimmerState& state) {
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

IPC::Socket1::SResponse handleDimmer(const IPC::Socket1::SRequest& request) {
    std::istringstream        stream(request.command);
    std::vector<std::string>  tokens;
    std::string               token;
    while (stream >> token)
        tokens.emplace_back(token);

    if (tokens.size() < 2)
        return IPC::Socket1::SResponse("dimmer: usage: dimmer set <selector> <preset> [trial] | confirm | clear\n");

    const auto& ACTION = tokens[1];

    if (ACTION == "clear") {
        if (tokens.size() >= 3) {
            const auto WINDOW = findWindow(tokens[2]);
            if (!WINDOW)
                return IPC::Socket1::SResponse("dimmer: window not found\n");
            removeStateForWindow(WINDOW);
            return IPC::Socket1::SResponse("dimmer: cleared\n");
        }
        clearStates();
        return IPC::Socket1::SResponse("dimmer: cleared\n");
    }

    if (ACTION == "confirm") {
        for (auto& state : g_states) {
            if (state.transformer)
                state.transformer->confirm();
        }
        return IPC::Socket1::SResponse("dimmer: confirmed\n");
    }

    if (ACTION == "presets") {
        std::string result;
        for (const auto NAME : filterShaderNames()) {
            result += NAME;
            result += '\n';
        }
        return IPC::Socket1::SResponse(result.empty() ? "dimmer: no presets\n" : result);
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
            result += ADDRESS + " | " + WINDOW->metadata().appID() + " | " + WINDOW->metadata().title() + " | " + it->preset + " | active\n";
            ++it;
        }
        return IPC::Socket1::SResponse(result.empty() ? "dimmer: no active filters\n" : result);
    }

    if (ACTION != "set")
        return IPC::Socket1::SResponse("dimmer: unknown action\n");

    if (tokens.size() < 4)
        return IPC::Socket1::SResponse("dimmer: usage: dimmer set <selector> <preset> [trial]\n");

    const auto& SELECTOR = tokens[2];
    const auto  PRESET   = toLower(tokens[3]);
    if (!findFilterShader(PRESET))
        return IPC::Socket1::SResponse("dimmer: unknown preset\n");

    int trialSeconds = DEFAULT_TRIAL_SECONDS;
    if (tokens.size() >= 5) {
        try {
            trialSeconds = std::stoi(tokens[4]);
        } catch (...) {
            return IPC::Socket1::SResponse("dimmer: invalid trial seconds\n");
        }
    }

    const auto WINDOW = findWindow(SELECTOR);
    if (!WINDOW)
        return IPC::Socket1::SResponse("dimmer: window not found\n");

    if (g_states.size() >= MAX_STATES)
        return IPC::Socket1::SResponse("dimmer: too many active filters\n");

    removeStateForWindow(WINDOW);

    auto* transformer = WINDOW->effects().transformers()->emplace<CDimmerTransformer>(WINDOW, PRESET, trialSeconds);
    if (!transformer)
        return IPC::Socket1::SResponse("dimmer: failed to attach transformer\n");

    g_states.emplace_back(SDimmerState{.window = WINDOW, .transformer = transformer, .preset = PRESET});
    g_pHyprRenderer->damageWindow(WINDOW, true);
    return IPC::Socket1::SResponse("dimmer: filter applied\n");
}

} // namespace

SP<IPC::Socket1::SCommand> g_dimmerCommand;

APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    PHANDLE = handle;

    g_dimmerCommand = HyprlandAPI::registerHyprCtlCommand(
        PHANDLE, IPC::Socket1::SCommand{
                     .name    = "dimmer",
                     .match   = IPC::Socket1::COMMAND_MATCH_PREFIX,
                     .handler = handleDimmer,
                 });

    if (!g_dimmerCommand)
        return PLUGIN_DESCRIPTION_INFO{"dimmer-hyprland", "Failed to register dimmer command", "dan", "0.1"};

    return PLUGIN_DESCRIPTION_INFO{"dimmer-hyprland", "Per-window visual filters", "dan", "0.1"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    clearStates();
    if (g_dimmerCommand) {
        HyprlandAPI::unregisterHyprCtlCommand(PHANDLE, g_dimmerCommand);
        g_dimmerCommand.reset();
    }
}
