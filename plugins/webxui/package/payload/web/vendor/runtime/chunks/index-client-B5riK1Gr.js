import { $ as create_element, $n as get_abort_signal_outside_reaction, $r as ASYNC, Ai as object_keys, An as dev_current_component_function, Ar as assignment_value_stale, At as set_inner_html, B as user_effect, Bn as set_component_context, Br as ownership_invalid_binding, Bt as is, C as component_root, Ci as get_descriptors, Cr as hydrating, Ct as replace_with, D as effect, Di as is_function, Dr as set_hydrate_node, Dt as set_element_default_checked, E as eager_effect, Ei as is_array, En as push_renderer, Er as reset, Et as set_element_checked, F as remove_effect_dom, Fn as is_runes, Fr as hydration_attribute_changed, Gn as snapshot, Gr as ATTACHMENT_KEY, H as validate_effect, Hn as get_error, Hr as select_multiple_invalid_value, Ht as increment, I as render_effect, In as mark_as_component, Ir as hydration_html_changed, It as style_remove_property, Jn as component_api_changed, Jr as HYDRATION_ERROR, K as add_event_listener, Kn as dynamic_void_element_content, Kr as FILENAME, Kt as set, L as resume_effect, Ln as pop, Lr as hydration_mismatch, Lt as style_set_property, M as managed, Mi as run_all, Mr as console_log_state, Mt as set_renderer_property, N as move_effect, Nr as event_handler_invalid, Nt as set_text_content, O as effect_root, Oi as is_promise, On as component_context, Or as set_hydrating, Ot as set_element_default_value, P as pause_effect, Pi as dev_fallback_default, Pr as hydratable_missing_but_expected, Pt as should_defer_append, Q as create_comment, Qn as effect_pending_outside_reaction, Qr as UNINITIALIZED, R as teardown, Rn as push, Rr as invalid_raw_snippet_render, S as branch, Si as get_descriptor, Sn as unset_context, St as remove_node, T as destroy_effect, Ti as has_own_property, Tn as pop_renderer, Tr as read_hydration_instruction, Tt as set_css_text, U as invoke_error_boundary, Un as set_signal_status, Ur as svelte_boundary_reset_noop, Ut as internal_set, V as user_pre_effect, Vn as set_dev_current_component_function, Vr as ownership_invalid_mutation, Vt as proxy, Wn as queue_micro_task, Wr as svelte_element_invalid_namespace, Wt as mutable_source, X as clear_text_content, Xn as each_key_duplicate, Xr as NAMESPACE_MATHML, Y as class_list_toggle, Yn as component_api_invalid_new, Yt as update, Z as create_anchor, Zn as each_key_volatile, Zr as NAMESPACE_SVG, Zt as tag, _ as add_form_reset_listener, _i as TEXT_CACHE, _r as store_invalid_shape, _t as node_type, a as get$1, ai as EFFECT_OFFSCREEN, an as is_flushing_sync, ar as props_rest_readonly, at as get_attribute, br as hydrate_next, bt as remove_child, ci as FORM_RESET_HANDLER, cn as view_batch, cr as snippet_renderer_mismatch, ct as get_next_sibling, dn as derived_safe_equal, dt as has_attribute, ei as ATTRIBUTES_CACHE, en as Batch, er as hydratable_missing_but_required, et as create_fragment, f as tick, fi as IS_XHTML, fr as invalid_snippet, ft as import_node, g as without_reactive_context, gi as STYLE_CACHE, gn as merge_target, gr as snippet_without_render_tag, gt as node_name, h as listen_to_event_and_reset_event, hi as STATE_SYMBOL, hr as lifecycle_outside_component, ht as merge_text_nodes, i as deep_read_state, ii as DIRTY, ir as props_invalid_value, ji as run, jn as dev_stack, jr as binding_property_non_reactive, jt as set_node_value, k as effect_tracking, ki as noop, kr as skip_nodes, kt as set_element_value, l as set_active_effect, li as HEAD_EFFECT, lr as svelte_boundary_reset_onerror, lt as get_node_value, m as listen, mn as flatten, mr as invalid_snippet_nullish, mt as insert_before, n as active_reaction, ni as DESTROYED, nr as invalid_snippet_in_custom_renderer, nt as create_text, o as get_abort_signal, oi as EFFECT_PRESERVED, or as renderer_cannot_cross, ot as get_first_child, p as untrack, pi as LEGACY_PROPS, pn as capture, pr as invalid_snippet_arguments, q as append_child, qn as bind_invalid_checkbox_value, qr as HMR, qt as source, ri as DESTROYING, rn as flushSync, rr as lifecycle_legacy_only, rt as dispatch_event$1, s as is_destroying_effect, si as EFFECT_TRANSPARENT, sn as set_before_effects, sr as rune_outside_svelte, st as get_last_child, t as active_effect, ti as CLASS_CACHE, tn as current_batch, tr as hydration_failed, tt as create_hydration_text, u as set_active_reaction, ui as HMR_ANCHOR, un as derived, ur as experimental_async_required, ut as get_parent_node, v as autofocus, vi as array_from, vn as run_after_blockers, vr as svelte_element_invalid_this_value, wi as get_prototype_of, wn as current_renderer, wr as next, wt as set_attribute$1, x as block, xr as hydrate_node, xt as remove_event_listener, yi as define_property, yr as safe_not_equal, yt as remove_attribute, z as template_effect, zr as lifecycle_double_unmount } from "./runtime-qOdt8oUj.js";
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/attachments/index.js
/**
* Creates an object key that will be recognised as an attachment when the object is spread onto an element,
* as a programmatic alternative to using `{@attach ...}`. This can be useful for library authors, though
* is generally not needed when building an app.
*
* ```svelte
* <script>
* 	import { createAttachmentKey } from 'svelte/attachments';
*
* 	const props = {
* 		class: 'cool',
* 		onclick: () => alert('clicked'),
* 		[createAttachmentKey()]: (node) => {
* 			node.textContent = 'attached!';
* 		}
* 	};
* <\/script>
*
* <button {...props}>click me</button>
* ```
* @since 5.29
*/
function createAttachmentKey() {
	return Symbol(ATTACHMENT_KEY);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/utils.js
var regex_return_characters = /\r/g;
/**
* @param {string} str
* @returns {string}
*/
function hash(str) {
	str = str.replace(regex_return_characters, "");
	let hash = 5381;
	let i = str.length;
	while (i--) hash = (hash << 5) - hash ^ str.charCodeAt(i);
	return (hash >>> 0).toString(36);
}
var VOID_ELEMENT_NAMES = [
	"area",
	"base",
	"br",
	"col",
	"command",
	"embed",
	"hr",
	"img",
	"input",
	"keygen",
	"link",
	"meta",
	"param",
	"source",
	"track",
	"wbr"
];
/**
* Returns `true` if `name` is of a void element
* @param {string} name
*/
function is_void(name) {
	return VOID_ELEMENT_NAMES.includes(name) || name.toLowerCase() === "!doctype";
}
/**
* @param {string} name
*/
function is_capture_event(name) {
	return name.endsWith("capture") && name !== "gotpointercapture" && name !== "lostpointercapture";
}
/** List of Element events that will be delegated */
var DELEGATED_EVENTS = [
	"beforeinput",
	"click",
	"change",
	"dblclick",
	"contextmenu",
	"focusin",
	"focusout",
	"input",
	"keydown",
	"keyup",
	"mousedown",
	"mousemove",
	"mouseout",
	"mouseover",
	"mouseup",
	"pointerdown",
	"pointermove",
	"pointerout",
	"pointerover",
	"pointerup",
	"touchend",
	"touchmove",
	"touchstart"
];
/**
* Returns `true` if `event_name` is a delegated event
* @param {string} event_name
*/
function can_delegate_event(event_name) {
	return DELEGATED_EVENTS.includes(event_name);
}
/**
* Attributes that are boolean, i.e. they are present or not present.
*/
var DOM_BOOLEAN_ATTRIBUTES = [
	"allowfullscreen",
	"async",
	"autofocus",
	"autoplay",
	"checked",
	"controls",
	"default",
	"disabled",
	"formnovalidate",
	"indeterminate",
	"inert",
	"ismap",
	"loop",
	"multiple",
	"muted",
	"nomodule",
	"novalidate",
	"open",
	"playsinline",
	"readonly",
	"required",
	"reversed",
	"seamless",
	"selected",
	"webkitdirectory",
	"defer",
	"disablepictureinpicture",
	"disableremoteplayback"
];
/**
* @type {Record<string, string>}
* List of attribute names that should be aliased to their property names
* because they behave differently between setting them as an attribute and
* setting them as a property.
*/
var ATTRIBUTE_ALIASES = {
	formnovalidate: "formNoValidate",
	ismap: "isMap",
	nomodule: "noModule",
	playsinline: "playsInline",
	readonly: "readOnly",
	defaultvalue: "defaultValue",
	defaultchecked: "defaultChecked",
	srcobject: "srcObject",
	novalidate: "noValidate",
	allowfullscreen: "allowFullscreen",
	disablepictureinpicture: "disablePictureInPicture",
	disableremoteplayback: "disableRemotePlayback"
};
/**
* @param {string} name
*/
function normalize_attribute(name) {
	name = name.toLowerCase();
	return ATTRIBUTE_ALIASES[name] ?? name;
}
[...DOM_BOOLEAN_ATTRIBUTES];
/**
* Subset of delegated events which should be passive by default.
* These two are already passive via browser defaults on window, document and body.
* But since
* - we're delegating them
* - they happen often
* - they apply to mobile which is generally less performant
* we're marking them as passive by default for other elements, too.
*/
var PASSIVE_EVENTS = ["touchstart", "touchmove"];
/**
* Returns `true` if `name` is a passive event
* @param {string} name
*/
function is_passive_event(name) {
	return PASSIVE_EVENTS.includes(name);
}
/** List of elements that require raw contents and should not have SSR comments put in them */
var RAW_TEXT_ELEMENTS = [
	"textarea",
	"script",
	"style",
	"title"
];
/** @param {string} name */
function is_raw_text_element(name) {
	return RAW_TEXT_ELEMENTS.includes(name);
}
/**
* Prevent devtools trying to make `location` a clickable link by inserting a zero-width space
* @template {string | undefined} T
* @param {T} location
* @returns {T};
*/
function sanitize_location(location) {
	return location?.replace(/\//g, "/​");
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/assign.js
/**
*
* @param {any} a
* @param {any} b
* @param {string} property
* @param {string} location
*/
function compare$1(a, b, property, location) {
	if (a !== b && typeof b === "object" && STATE_SYMBOL in b) assignment_value_stale(property, sanitize_location(location));
	return a;
}
/**
* @param {any} object
* @param {string} property
* @param {string} operator
* @param {any} rhs
* @param {string} location
*/
function assign(object, property, operator, rhs, location) {
	return compare$1(operator === "=" ? object[property] = rhs : operator === "&&=" ? object[property] &&= rhs() : operator === "||=" ? object[property] ||= rhs() : operator === "??=" ? object[property] ??= rhs() : null, untrack(() => object[property]), property, location);
}
/**
* @param {any} object
* @param {string} property
* @param {string} operator
* @param {any} rhs
* @param {string} location
*/
async function assign_async(object, property, operator, rhs, location) {
	return compare$1(operator === "=" ? object[property] = await rhs : operator === "&&=" ? object[property] &&= await rhs() : operator === "||=" ? object[property] ||= await rhs() : operator === "??=" ? object[property] ??= await rhs() : null, untrack(() => object[property]), property, location);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/css.js
/** @type {Map<String, Set<HTMLStyleElement>>} */
var all_styles = /* @__PURE__ */ new Map();
/**
* @param {String} hash
* @param {HTMLStyleElement} style
*/
function register_style(hash, style) {
	var styles = all_styles.get(hash);
	if (!styles) {
		styles = /* @__PURE__ */ new Set();
		all_styles.set(hash, styles);
	}
	styles.add(style);
}
/**
* @param {String} hash
*/
function cleanup_styles(hash) {
	var styles = all_styles.get(hash);
	if (!styles) return;
	for (const style of styles) remove_node(style);
	all_styles.delete(hash);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/elements.js
/** @import { DevStackEntry, SourceLocation } from '#client' */
/**
* @param {Element} element
* @param {{ file: string, line: number, column: number }} loc
* @param {DevStackEntry | null} parent
*/
function set_dev_metadata(element, loc, parent = dev_stack) {
	define_property(element, "__svelte_meta", {
		value: {
			parent,
			loc,
			component: component_context
		},
		enumerable: false,
		writable: true,
		configurable: true
	});
}
/**
* Assign locations immediately after cloning, before blocks or child components insert elements.
* During hydration, the compiler calls the factory's `hydrate_assign_locations` method after the
* template's children have their own locations and can be skipped.
* @param {() => DocumentFragment | Element} fn
* @param {string} filename
* @param {SourceLocation[]} locations
*/
function add_locations(fn, filename, locations) {
	var create = () => {
		var dom = fn();
		if (!hydrating) assign_locations$1(node_type(dom) === 11 ? /* @__PURE__ */ get_first_child(dom) : dom, filename, locations);
		return dom;
	};
	create.hydrate_assign_locations = (node) => {
		if (hydrating) assign_locations$1(node, filename, locations);
	};
	return create;
}
/**
* @param {Element} element
* @param {string} filename
* @param {SourceLocation} location
*/
function assign_location(element, filename, location) {
	set_dev_metadata(element, {
		file: filename,
		line: location[0],
		column: location[1]
	});
	if (location[2]) assign_locations$1(/* @__PURE__ */ get_first_child(element), filename, location[2]);
}
/**
* @param {Node | null} node
* @param {string} filename
* @param {SourceLocation[]} locations
*/
function assign_locations$1(node, filename, locations) {
	var i = 0;
	var depth = 0;
	while (node && i < locations.length) {
		if (hydrating && node_type(node) === 8) {
			const data = get_node_value(node) ?? "";
			if (data[0] === "[") depth += 1;
			else if (data[0] === "]") depth -= 1;
		}
		if (depth === 0 && node_type(node) === 1 && !node.__svelte_meta) assign_location(node, filename, locations[i++]);
		node = /* @__PURE__ */ get_next_sibling(node);
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/events.js
/**
* Used on elements, as a map of event type -> event handler,
* and on events themselves to track which element handled an event
*/
var event_symbol = Symbol("events");
var propagation_stopped_at = Symbol("propagation stopped at");
/** @type {Set<string>} */
var all_registered_events = /* @__PURE__ */ new Set();
/** @type {Set<(events: Array<string>) => void>} */
var root_event_handles = /* @__PURE__ */ new Set();
/**
* SSR adds onload and onerror attributes to catch those events before the hydration.
* This function detects those cases, removes the attributes and replays the events.
* @param {HTMLElement} dom
*/
function replay_events(dom) {
	if (!hydrating) return;
	remove_attribute(dom, "onload");
	remove_attribute(dom, "onerror");
	const event = dom.__e;
	if (event !== void 0) {
		dom.__e = void 0;
		queueMicrotask(() => {
			if (dom.isConnected) dispatch_event$1(dom, event);
		});
	}
}
/**
* @param {string} event_name
* @param {EventTarget} dom
* @param {EventListener} [handler]
* @param {AddEventListenerOptions} [options]
*/
function create_event(event_name, dom, handler, options = {}) {
	var is_custom_renderer = current_renderer != null;
	/**
	* @this {EventTarget}
	* @param  {...any} args
	*/
	function target_handler(...args) {
		if (is_custom_renderer) return without_reactive_context(() => {
			return handler?.apply(this, args);
		});
		var event = args[0];
		if (!options.capture) handle_event_propagation.call(dom, event);
		if (options.capture || event[propagation_stopped_at] !== dom) return without_reactive_context(() => {
			return handler?.call(this, event);
		});
	}
	add_event_listener(dom, event_name, target_handler, options);
	return target_handler;
}
/**
* @param {string} event_name
* @param {Element} dom
* @param {EventListener} [handler]
* @param {boolean} [capture]
* @param {boolean} [passive]
* @returns {void}
*/
function event(event_name, dom, handler, capture, passive) {
	var options = {
		capture,
		passive
	};
	var target_handler = create_event(event_name, dom, handler, options);
	if (current_renderer == null && (dom === document.body || dom === window || dom === document || dom instanceof HTMLMediaElement)) teardown(() => {
		remove_event_listener(dom, event_name, target_handler, options);
	});
}
/**
* @param {string} event_name
* @param {Element} element
* @param {EventListener} [handler]
* @returns {void}
*/
function delegated(event_name, element, handler) {
	(element[event_symbol] ??= {})[event_name] = handler;
}
/**
* @param {Array<string>} events
* @returns {void}
*/
function delegate(events) {
	for (var i = 0; i < events.length; i++) all_registered_events.add(events[i]);
	for (var fn of root_event_handles) fn(events);
}
/**
* How many delegation roots are listening to each event type on each node
* @type {Map<EventTarget, Map<string, number>>}
*/
var delegated_listeners = /* @__PURE__ */ new Map();
/**
* Makes `target` a root for delegated events: listens on `target` and on `document`
* for every delegated event type, including types registered later, and dispatches
* them to the handlers set with `delegated(...)`. Used for `mount`/`hydrate` targets,
* and for DOM containers that DOM content is rendered into from a custom renderer.
*
* This always uses DOM methods directly (rather than renderer-aware operations),
* since it may be torn down while a custom renderer is active.
* @param {EventTarget} target
* @returns {() => void} stops listening
*/
function listen_to_delegated_events(target) {
	/** @type {Set<string>} */
	var registered_events = /* @__PURE__ */ new Set();
	/** @param {Array<string>} events */
	var event_handle = (events) => {
		for (var i = 0; i < events.length; i++) {
			var event_name = events[i];
			if (registered_events.has(event_name)) continue;
			registered_events.add(event_name);
			var passive = is_passive_event(event_name);
			for (const node of [target, document]) {
				var counts = delegated_listeners.get(node);
				if (counts === void 0) {
					counts = /* @__PURE__ */ new Map();
					delegated_listeners.set(node, counts);
				}
				var count = counts.get(event_name);
				if (count === void 0) {
					node.addEventListener(event_name, handle_event_propagation, { passive });
					counts.set(event_name, 1);
				} else counts.set(event_name, count + 1);
			}
		}
	};
	event_handle(array_from(all_registered_events));
	root_event_handles.add(event_handle);
	return () => {
		for (var event_name of registered_events) for (const node of [target, document]) {
			var counts = delegated_listeners.get(node);
			var count = counts.get(event_name);
			if (--count == 0) {
				node.removeEventListener(event_name, handle_event_propagation);
				counts.delete(event_name);
				if (counts.size === 0) delegated_listeners.delete(node);
			} else counts.set(event_name, count);
		}
		root_event_handles.delete(event_handle);
	};
}
var last_propagated_event = null;
var last_propagated_event_clear_scheduled = false;
/**
* @this {EventTarget}
* @param {Event} event
* @returns {void}
*/
function handle_event_propagation(event) {
	var handler_element = this;
	var was_stopped = event.cancelBubble;
	if (was_stopped && event[propagation_stopped_at] === handler_element) return;
	if (!was_stopped) delete event[propagation_stopped_at];
	var owner_document = handler_element.ownerDocument;
	var event_name = event.type;
	var path = event.composedPath?.() || [];
	var current_target = path[0] || event.target;
	last_propagated_event = event;
	if (!last_propagated_event_clear_scheduled) {
		last_propagated_event_clear_scheduled = true;
		setTimeout(() => {
			last_propagated_event_clear_scheduled = false;
			last_propagated_event = null;
		});
	}
	var path_idx = 0;
	var handled_at = last_propagated_event === event && event[event_symbol];
	if (handled_at) {
		var at_idx = path.indexOf(handled_at);
		if (at_idx !== -1 && (handler_element === document || handler_element === window)) {
			event[event_symbol] = handler_element;
			return;
		}
		var handler_idx = path.indexOf(handler_element);
		if (handler_idx === -1) return;
		if (at_idx <= handler_idx) path_idx = at_idx;
	}
	current_target = path[path_idx] || event.target;
	if (current_target === handler_element) return;
	define_property(event, "currentTarget", {
		configurable: true,
		get() {
			return current_target || owner_document;
		}
	});
	var previous_reaction = active_reaction;
	var previous_effect = active_effect;
	set_active_reaction(null);
	set_active_effect(null);
	try {
		/**
		* @type {unknown}
		*/
		var throw_error;
		/**
		* @type {unknown[]}
		*/
		var other_errors = [];
		while (current_target !== null) {
			if (current_target === handler_element) break;
			try {
				var delegated = current_target[event_symbol]?.[event_name];
				if (delegated != null && (!current_target.disabled || event.target === current_target)) delegated.call(current_target, event);
			} catch (error) {
				if (throw_error) other_errors.push(error);
				else throw_error = error;
			}
			if (event.cancelBubble) {
				if (!was_stopped) event[propagation_stopped_at] = handler_element;
				break;
			}
			path_idx++;
			current_target = path_idx < path.length ? path[path_idx] : null;
		}
		if (throw_error) {
			for (let error of other_errors) queueMicrotask(() => {
				throw error;
			});
			throw throw_error;
		}
	} finally {
		current_target = null;
		event[event_symbol] = handler_element;
		delete event.currentTarget;
		set_active_reaction(previous_reaction);
		set_active_effect(previous_effect);
	}
}
/**
* In dev, warn if an event handler is not a function, as it means the
* user probably called the handler or forgot to add a `() =>`
* @param {() => (event: Event, ...args: any) => void} thunk
* @param {EventTarget} element
* @param {[Event, ...any]} args
* @param {any} component
* @param {[number, number]} [loc]
* @param {boolean} [remove_parens]
*/
function apply(thunk, element, args, component, loc, has_side_effects = false, remove_parens = false) {
	let handler;
	let error;
	try {
		handler = thunk();
	} catch (e) {
		error = e;
	}
	if (typeof handler !== "function" && (has_side_effects || handler != null || error)) {
		const filename = component?.[FILENAME];
		const location = loc ? ` at ${filename}:${loc[0]}:${loc[1]}` : ` in ${filename}`;
		const phase = args[0]?.eventPhase < Event.BUBBLING_PHASE ? "capture" : "";
		const description = `\`${args[0]?.type + phase}\` handler${location}`;
		event_handler_invalid(description, remove_parens ? "remove the trailing `()`" : "add a leading `() =>`");
		if (error) throw error;
	}
	handler?.apply(element, args);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/reconciler.js
var policy = globalThis?.window?.trustedTypes && /* @__PURE__ */ globalThis.window.trustedTypes.createPolicy("svelte-trusted-html", { 
/** @param {string} html */
createHTML: (html) => {
	return html;
} });
/** @param {string} html */
function create_trusted_html(html) {
	return policy?.createHTML(html) ?? html;
}
/**
* @param {string} html
*/
function create_fragment_from_html(html) {
	var elem = create_element("template");
	set_inner_html(elem, create_trusted_html(html.replaceAll("<!>", "<!---->")));
	return elem.content;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/template.js
/** @import { Effect, EffectNodes, TemplateNode } from '#client' */
/** @import { TemplateStructure } from './types' */
var TEMPLATE_TAG = IS_XHTML ? "template" : "TEMPLATE";
var SCRIPT_TAG = IS_XHTML ? "script" : "SCRIPT";
/**
* @param {TemplateNode} start
* @param {TemplateNode | null} end
*/
function assign_nodes(start, end) {
	var effect = active_effect;
	if (effect.nodes === null) effect.nodes = {
		start,
		end,
		a: null,
		t: null
	};
}
/**
* @param {string} content
* @param {number} flags
* @returns {() => Node | Node[]}
*/
/*#__NO_SIDE_EFFECTS__*/
function from_html(content, flags) {
	var is_fragment = (flags & 1) !== 0;
	/** @type {Node} */
	var node;
	/**
	* Whether or not the first item is a text/element node. If not, we need to
	* create an additional comment node to act as `effect.nodes.start`
	*/
	var has_start = !content.startsWith("<!>");
	return () => {
		if (hydrating) {
			assign_nodes(hydrate_node, null);
			return hydrate_node;
		}
		if (node === void 0) {
			node = create_fragment_from_html(has_start ? content : "<!>" + content);
			if (!is_fragment) node = /* @__PURE__ */ get_first_child(node);
		}
		var clone = import_node(node, true);
		if (is_fragment) assign_nodes(/* @__PURE__ */ get_first_child(clone), get_last_child(clone));
		else assign_nodes(clone, clone);
		return clone;
	};
}
/**
* @param {string} content
* @param {number} flags
* @param {'svg' | 'math'} ns
* @returns {() => Node | Node[]}
*/
/*#__NO_SIDE_EFFECTS__*/
function from_namespace(content, flags, ns = "svg") {
	/**
	* Whether or not the first item is a text/element node. If not, we need to
	* create an additional comment node to act as `effect.nodes.start`
	*/
	var has_start = !content.startsWith("<!>");
	var is_fragment = (flags & 1) !== 0;
	var wrapped = `<${ns}>${has_start ? content : "<!>" + content}</${ns}>`;
	/** @type {Element | DocumentFragment} */
	var node;
	return () => {
		if (hydrating) {
			assign_nodes(hydrate_node, null);
			return hydrate_node;
		}
		if (!node) {
			var fragment = create_fragment_from_html(wrapped);
			var root = /* @__PURE__ */ get_first_child(fragment);
			if (is_fragment) {
				node = create_fragment();
				while (/* @__PURE__ */ get_first_child(root)) append_child(node, /* @__PURE__ */ get_first_child(root));
			} else node = /* @__PURE__ */ get_first_child(root);
		}
		var clone = import_node(node, true);
		if (is_fragment) assign_nodes(/* @__PURE__ */ get_first_child(clone), get_last_child(clone));
		else assign_nodes(clone, clone);
		return clone;
	};
}
/**
* @param {string} content
* @param {number} flags
*/
/*#__NO_SIDE_EFFECTS__*/
function from_svg(content, flags) {
	return /* @__PURE__ */ from_namespace(content, flags, "svg");
}
/**
* @param {string} content
* @param {number} flags
*/
/*#__NO_SIDE_EFFECTS__*/
function from_mathml(content, flags) {
	return /* @__PURE__ */ from_namespace(content, flags, "math");
}
/**
* @param {TemplateStructure[]} structure
* @param {typeof NAMESPACE_SVG | typeof NAMESPACE_MATHML | undefined} [ns]
*/
function fragment_from_tree(structure, ns) {
	var fragment = create_fragment();
	for (var item of structure) {
		if (typeof item === "string") {
			append_child(fragment, create_text(item));
			continue;
		}
		if (item === void 0 || item[0][0] === "/") {
			append_child(fragment, create_comment(item ? item[0].slice(3) : ""));
			continue;
		}
		const [name, attributes, ...children] = item;
		const namespace = name === "svg" ? NAMESPACE_SVG : name === "math" ? NAMESPACE_MATHML : ns;
		var element = create_element(name, namespace, attributes?.is);
		for (var key in attributes) set_attribute$1(element, key, attributes[key]);
		if (children.length > 0) {
			var target = node_name(element) === TEMPLATE_TAG ? element.content : element;
			append_child(target, fragment_from_tree(children, node_name(element) === "foreignObject" ? void 0 : namespace));
		}
		append_child(fragment, element);
	}
	return fragment;
}
/**
* @param {TemplateStructure[]} structure
* @param {number} flags
* @returns {() => Node | Node[]}
*/
/*#__NO_SIDE_EFFECTS__*/
function from_tree(structure, flags) {
	var is_fragment = (flags & 1) !== 0;
	const ns = (flags & 4) !== 0 ? NAMESPACE_SVG : (flags & 8) !== 0 ? NAMESPACE_MATHML : void 0;
	/** The DOM template that is cloned for each instance @type {Node | undefined} */
	var node;
	function create() {
		var fragment = fragment_from_tree(structure, ns);
		return is_fragment ? fragment : /* @__PURE__ */ get_first_child(fragment);
	}
	return () => {
		if (hydrating) {
			assign_nodes(hydrate_node, null);
			return hydrate_node;
		}
		/** @type {TemplateNode} */
		var clone;
		if (current_renderer !== null) clone = create();
		else {
			node ??= create();
			clone = import_node(node, true);
		}
		if (is_fragment) assign_nodes(/* @__PURE__ */ get_first_child(clone), get_last_child(clone));
		else assign_nodes(clone, clone);
		return clone;
	};
}
/**
* @param {() => Element | DocumentFragment} fn
*/
function with_script(fn) {
	return () => run_scripts(fn());
}
/**
* Creating a document fragment from HTML that contains script tags will not execute
* the scripts. We need to replace the script tags with new ones so that they are executed.
* @param {Element | DocumentFragment} node
* @returns {Node | Node[]}
*/
function run_scripts(node) {
	if (hydrating) return node;
	const is_fragment = node_type(node) === 11;
	const scripts = node_name(node) === SCRIPT_TAG ? [node] : node.querySelectorAll("script");
	const effect = active_effect;
	for (const script of scripts) {
		const clone = create_element("script");
		for (var attribute of script.attributes) set_attribute$1(clone, attribute.name, attribute.value);
		set_text_content(clone, script.textContent ?? "");
		if (is_fragment ? /* @__PURE__ */ get_first_child(node) === script : node === script) effect.nodes.start = clone;
		if (is_fragment ? get_last_child(node) === script : node === script) effect.nodes.end = clone;
		replace_with(script, clone);
	}
	return node;
}
/**
* Don't mark this as side-effect-free, hydration needs to walk all nodes
* @param {any} value
*/
function text(value = "") {
	if (!hydrating) {
		var t = create_text(value + "");
		assign_nodes(t, t);
		return t;
	}
	var node = hydrate_node;
	if (node_type(node) !== 3) {
		insert_before(node, node = create_hydration_text());
		set_hydrate_node(node);
	} else merge_text_nodes(node);
	assign_nodes(node, node);
	return node;
}
/**
* @returns {TemplateNode | DocumentFragment}
*/
function comment() {
	if (hydrating) {
		assign_nodes(hydrate_node, null);
		return hydrate_node;
	}
	var frag = create_fragment();
	var start = create_comment("");
	var anchor = create_anchor();
	append_child(frag, start);
	append_child(frag, anchor);
	assign_nodes(start, anchor);
	return frag;
}
/**
* Assign the created (or in hydration mode, traversed) dom elements to the current block
* and insert the elements into the dom (in client mode).
* @param {Text | Comment | Element} anchor
* @param {DocumentFragment | Element} dom
*/
function append(anchor, dom) {
	if (hydrating) {
		var effect = active_effect;
		if ((effect.f & 32768) === 0 || effect.nodes.end === null) effect.nodes.end = hydrate_node;
		hydrate_next();
		return;
	}
	if (anchor === null) return;
	insert_before(anchor, dom);
}
/**
* Create (or hydrate) an unique UID for the component instance.
*/
function props_id() {
	let node_value;
	if (hydrating && hydrate_node && node_type(hydrate_node) === 8 && (node_value = get_node_value(hydrate_node))?.startsWith(`$`)) {
		const id = node_value.substring(1);
		hydrate_next();
		return id;
	}
	(globalThis.__svelte ??= {}).uid ??= 1;
	return `c${globalThis.__svelte.uid++}`;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/reactivity/create-subscriber.js
/**
* Returns a `subscribe` function that integrates external event-based systems with Svelte's reactivity.
* It's particularly useful for integrating with web APIs like `MediaQuery`, `IntersectionObserver`, or `WebSocket`.
*
* If `subscribe` is called inside an effect (including indirectly, for example inside a getter),
* the `start` callback will be called with an `update` function. Whenever `update` is called, the effect re-runs.
*
* If `start` returns a cleanup function, it will be called when the effect is destroyed.
*
* If `subscribe` is called in multiple effects, `start` will only be called once as long as the effects
* are active, and the returned teardown function will only be called when all effects are destroyed.
*
* It's best understood with an example. Here's an implementation of [`MediaQuery`](https://svelte.dev/docs/svelte/svelte-reactivity#MediaQuery):
*
* ```js
* import { createSubscriber } from 'svelte/reactivity';
* import { on } from 'svelte/events';
*
* export class MediaQuery {
* 	#query;
* 	#subscribe;
*
* 	constructor(query) {
* 		this.#query = window.matchMedia(`(${query})`);
*
* 		this.#subscribe = createSubscriber((update) => {
* 			// when the `change` event occurs, re-run any effects that read `this.current`
* 			const off = on(this.#query, 'change', update);
*
* 			// stop listening when all the effects are destroyed
* 			return () => off();
* 		});
* 	}
*
* 	get current() {
* 		// This makes the getter reactive, if read in an effect
* 		this.#subscribe();
*
* 		// Return the current state of the query, whether or not we're in an effect
* 		return this.#query.matches;
* 	}
* }
* ```
* @param {(update: () => void) => (() => void) | void} start
* @since 5.7.0
*/
function createSubscriber(start) {
	let subscribers = 0;
	let version = source(0);
	/** @type {(() => void) | void} */
	let stop;
	if (dev_fallback_default) tag(version, "createSubscriber version");
	return () => {
		if (effect_tracking()) {
			get$1(version);
			render_effect(() => {
				if (subscribers === 0) stop = untrack(() => start(() => increment(version)));
				subscribers += 1;
				return () => {
					queue_micro_task(() => {
						subscribers -= 1;
						if (subscribers === 0) {
							stop?.();
							stop = void 0;
							increment(version);
						}
					});
				};
			});
		}
	};
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/boundary.js
/** @import { Effect, Source, TemplateNode, } from '#client' */
/**
* @typedef {{
* 	 onerror?: ((error: unknown, reset: () => void) => void) | null;
*   failed?: ((anchor: Node, error: () => unknown, reset: () => () => void) => void) | null;
*   pending?: ((anchor: Node) => void) | null;
* }} BoundaryProps
*/
var flags = EFFECT_TRANSPARENT | EFFECT_PRESERVED;
/**
* Whether a `<svelte:boundary>` was ever created (i.e. `boundary` was called). Until then every boundary is a
* root boundary created by `mount`/`hydrate` (which construct `Boundary` directly), which has neither `failed` nor
* `onerror`, so `Boundary#error` always rethrows and the error handling of `<svelte:boundary>` can be skipped.
* Since this is only assigned in `boundary`, bundlers treat it as `false` when that isn't bundled, and remove
* the error handling it guards from apps without `<svelte:boundary>`. It must be the first operand of those
* guards so that they can be folded away
*/
var boundaries_used = false;
/**
* @param {TemplateNode} node
* @param {BoundaryProps} props
* @param {((anchor: Node) => void)} children
* @param {((error: unknown) => unknown) | undefined} [transform_error]
* @returns {void}
*/
function boundary(node, props, children, transform_error) {
	boundaries_used = true;
	new Boundary(node, props, children, transform_error);
}
var Boundary = class {
	/** @type {Boundary | null} */
	parent;
	is_pending = false;
	/**
	* API-level transformError transform function. Transforms errors before they reach the `failed` snippet.
	* Inherited from parent boundary, or defaults to identity.
	* @type {(error: unknown) => unknown}
	*/
	transform_error;
	/** @type {TemplateNode} */
	#anchor;
	/** @type {TemplateNode | null} */
	#hydrate_open = hydrating ? hydrate_node : null;
	/** @type {BoundaryProps} */
	#props;
	/** @type {((anchor: Node) => void)} */
	#children;
	/** @type {Effect} */
	#effect;
	/** @type {Effect | null} */
	#main_effect = null;
	/** @type {Effect | null} */
	#pending_effect = null;
	/** @type {Effect | null} */
	#failed_effect = null;
	/** @type {DocumentFragment | null} */
	#offscreen_fragment = null;
	/**
	* The number of pending async deriveds/expressions. Public so that `pending()` can
	* create the `effect_pending` source with the current count
	*/
	local_pending_count = 0;
	#pending_count_update_queued = false;
	/**
	* User effects created inside this boundary. They will run when the boundary is revealed
	* @type {Effect[]}
	*/
	#effects = [];
	/**
	* A source containing the number of pending async deriveds/expressions.
	* Only created if `$effect.pending()` is used inside the boundary,
	* otherwise updating the source results in needless `Batch.ensure()`
	* calls followed by no-op flushes. Created and cleared by `pending()` (outside the class, so
	* that `createSubscriber` is tree-shaken when `$effect.pending()` is unused)
	* @type {Source<number> | null}
	*/
	effect_pending = null;
	/**
	* Subscribes the current reaction to `effect_pending`. Created by `pending()` on first use
	* @type {(() => void) | null}
	*/
	effect_pending_subscriber = null;
	/**
	* @param {TemplateNode} node
	* @param {BoundaryProps} props
	* @param {((anchor: Node) => void)} children
	* @param {((error: unknown) => unknown) | undefined} [transform_error]
	*/
	constructor(node, props, children, transform_error) {
		this.#anchor = node;
		this.#props = props;
		this.#children = (anchor) => {
			var effect = active_effect;
			effect.b = this;
			effect.f |= 128;
			children(anchor);
		};
		this.parent = active_effect.b;
		this.transform_error = transform_error ?? this.parent?.transform_error ?? ((e) => e);
		this.#effect = block(() => {
			if (hydrating) {
				const comment_data = read_hydration_instruction(this.#hydrate_open);
				hydrate_next();
				if (comment_data.startsWith("[?")) {
					const serialized_error = JSON.parse(comment_data.slice(2));
					this.#hydrate_failed_content(serialized_error);
				} else this.#hydrate_resolved_content();
			} else this.#render();
		}, flags);
		if (hydrating) this.#anchor = hydrate_node;
	}
	#hydrate_resolved_content() {
		var was_hydrating = hydrating;
		try {
			this.#main_effect = branch(() => this.#children(this.#anchor));
		} catch (error) {
			if (was_hydrating) set_hydrating(true);
			this.error(error);
		}
	}
	/**
	* @param {unknown} error The deserialized error from the server's hydration comment
	*/
	#hydrate_failed_content(error) {
		const failed = this.#props.failed;
		const { reset, invoke_onerror } = this.#create_reset(error);
		queue_micro_task(invoke_onerror);
		if (!failed) return;
		this.#failed_effect = branch(() => {
			failed(this.#anchor, () => error, () => reset);
		});
	}
	/**
	* Creates the `reset` function for a failed boundary, along with a function
	* that invokes `onerror` with it (if provided)
	* @param {unknown} error
	* @returns {{ reset: () => void, invoke_onerror: () => void }}
	*/
	#create_reset(error) {
		var did_reset = false;
		var calling_on_error = false;
		const reset = () => {
			if (this.#is_destroyed()) return;
			if (did_reset) {
				svelte_boundary_reset_noop();
				return;
			}
			did_reset = true;
			if (calling_on_error) svelte_boundary_reset_onerror();
			if (this.#failed_effect !== null) pause_effect(this.#failed_effect, () => {
				this.#failed_effect = null;
			});
			this.#run(() => {
				this.#render();
			});
		};
		const invoke_onerror = () => {
			if (this.#is_destroyed()) return;
			try {
				calling_on_error = true;
				this.#props.onerror?.(error, reset);
				calling_on_error = false;
			} catch (err) {
				invoke_error_boundary(err, this.#effect && this.#effect.parent);
			}
		};
		return {
			reset,
			invoke_onerror
		};
	}
	#is_destroyed() {
		return (this.#effect.f & (DESTROYED | DESTROYING)) !== 0;
	}
	#hydrate_pending_content() {
		this.#props.pending;
	}
	#render() {
		try {
			this.local_pending_count = 0;
			this.#main_effect = branch(() => {
				this.#children(this.#anchor);
			});
			Batch.ensure();
		} catch (error) {
			this.error(error);
		}
	}
	/**
	* Defer an effect inside a pending boundary until the boundary resolves
	* @param {Effect} effect
	*/
	defer_effect(effect) {
		this.#effects.push(effect);
	}
	/**
	* @template T
	* @param {() => T} fn
	*/
	#run(fn) {
		var previous_effect = active_effect;
		var previous_reaction = active_reaction;
		var previous_ctx = component_context;
		set_active_effect(this.#effect);
		set_active_reaction(this.#effect);
		set_component_context(this.#effect.ctx);
		try {
			Batch.ensure();
			return fn();
		} finally {
			set_active_effect(previous_effect);
			set_active_reaction(previous_reaction);
			set_component_context(previous_ctx);
		}
	}
	/**
	* @param {Batch} batch
	*/
	is_ready(batch) {
		return batch.is_boundary_ready(this.#main_effect);
	}
	reveal() {
		this.is_pending = false;
		if (this.#pending_effect) pause_effect(this.#pending_effect, () => {
			this.#pending_effect = null;
		});
		if (this.#offscreen_fragment) try {
			insert_before(this.#anchor, this.#offscreen_fragment);
			this.#offscreen_fragment = null;
		} finally {}
	}
	/**
	* @param {Effect[]} queue
	*/
	queue_effects(queue) {
		for (const effect of this.#effects) {
			set_signal_status(effect, DIRTY);
			queue.push(effect);
		}
		this.#effects.length = 0;
	}
	/**
	* Update the source that powers `$effect.pending()` inside this boundary.
	* Do not call from inside the class
	* @param {1 | -1} d
	*/
	update_effect_pending(d) {}
	/** @param {unknown} error */
	error(error) {
		if (error === HYDRATION_ERROR) throw error;
		if (!boundaries_used || !this.#props.onerror && !this.#props.failed) throw error;
		this.#handle_error(error);
	}
	/**
	* @param {unknown} error
	*/
	#handle_error(error) {
		if (!boundaries_used) return;
		if (this.#main_effect) {
			destroy_effect(this.#main_effect);
			this.#main_effect = null;
		}
		if (this.#pending_effect) {
			destroy_effect(this.#pending_effect);
			this.#pending_effect = null;
		}
		if (this.#failed_effect) {
			destroy_effect(this.#failed_effect);
			this.#failed_effect = null;
		}
		if (hydrating) {
			set_hydrate_node(this.#hydrate_open);
			next();
			set_hydrate_node(skip_nodes());
		}
		let failed = this.#props.failed;
		/** @param {unknown} transformed_error */
		const handle_error_result = (transformed_error) => {
			if (this.#is_destroyed()) return;
			const { reset, invoke_onerror } = this.#create_reset(transformed_error);
			invoke_onerror();
			if (failed && !this.#is_destroyed()) this.#failed_effect = this.#run(() => {
				try {
					return branch(() => {
						var effect = active_effect;
						effect.b = this;
						effect.f |= 128;
						failed(this.#anchor, () => transformed_error, () => reset);
					});
				} catch (error) {
					invoke_error_boundary(error, this.#effect.parent);
					return null;
				}
			});
		};
		queue_micro_task(() => {
			if (this.#is_destroyed()) return;
			/** @type {unknown} */
			var result;
			try {
				result = this.transform_error(error);
			} catch (e) {
				invoke_error_boundary(e, this.#effect && this.#effect.parent);
				return;
			}
			if (result !== null && typeof result === "object" && typeof result.then === "function")
 /** @type {any} */ result.then(
				handle_error_result,
				/** @param {unknown} e */
				(e) => invoke_error_boundary(e, this.#effect && this.#effect.parent)
			);
			else handle_error_result(result);
		});
	}
};
function pending$1() {
	if (active_effect === null) effect_pending_outside_reaction();
	const boundary = active_effect.b;
	if (boundary === null) return 0;
	boundary.effect_pending_subscriber ??= createSubscriber(() => {
		boundary.effect_pending = source(boundary.local_pending_count);
		if (dev_fallback_default) tag(boundary.effect_pending, "$effect.pending()");
		return () => {
			boundary.effect_pending = null;
		};
	});
	boundary.effect_pending_subscriber();
	return get$1(boundary.effect_pending);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/render.js
/** @import { ComponentContext, Effect, EffectNodes, TemplateNode } from '#client' */
/** @import { Component, ComponentType, SvelteComponent, MountOptions } from '../../index.js' */
/** @import { Renderer } from './custom-renderer/types.js' */
/**
* This is normally true — block effects should run their intro transitions —
* but is false during hydration (unless `options.intro` is `true`) and
* when creating the children of a `<svelte:element>` that just changed tag
*/
var should_intro = true;
/** @param {boolean} value */
function set_should_intro(value) {
	should_intro = value;
}
/**
* @param {Element} text
* @param {string} value
* @returns {void}
*/
function set_text(text, value) {
	var str = value == null ? "" : typeof value === "object" ? `${value}` : value;
	if (str !== (text[TEXT_CACHE] ??= get_node_value(text))) {
		/** @type {any} */ text[TEXT_CACHE] = str;
		set_node_value(text, `${str}`);
	}
}
/**
* Mounts a component to the given target and returns the exports and potentially the props (if compiled with `accessors: true`) of the component.
* Transitions will play during the initial render unless the `intro` option is set to `false`.
*
* @template {Record<string, any>} Props
* @template {Record<string, any>} Exports
* @template [Renderer=undefined]
* @param {ComponentType<SvelteComponent<Props>> | Component<Props, Exports, any>} component
* @param {MountOptions<Props, Renderer>} options
* @returns {Exports}
*/
function mount(component, options) {
	return _mount(component, options);
}
/**
* Hydrates a component on the given target and returns the exports and potentially the props (if compiled with `accessors: true`) of the component
*
* @template {Record<string, any>} Props
* @template {Record<string, any>} Exports
* @template [Renderer=undefined]
* @param {ComponentType<SvelteComponent<Props>> | Component<Props, Exports, any>} component
* @param {{} extends Props ? {
* 		target: Document | Element | ShadowRoot;
* 		props?: Props;
* 		events?: Record<string, (e: any) => any>;
*  	context?: Map<any, any>;
* 		intro?: boolean;
* 		recover?: boolean;
*		transformError?: (error: unknown) => unknown;
* 	} : {
* 		target: Document | Element | ShadowRoot;
* 		props: Props;
* 		events?: Record<string, (e: any) => any>;
*  	context?: Map<any, any>;
* 		intro?: boolean;
* 		recover?: boolean;
*		transformError?: (error: unknown) => unknown;
* 	}} options
* @returns {Exports}
*/
function hydrate(component, options) {
	options.intro = options.intro ?? false;
	const target = options.target;
	const was_hydrating = hydrating;
	const previous_hydrate_node = hydrate_node;
	try {
		var anchor = /* @__PURE__ */ get_first_child(target);
		while (anchor && (node_type(anchor) !== 8 || get_node_value(anchor) !== "[")) anchor = /* @__PURE__ */ get_next_sibling(anchor);
		if (!anchor) throw HYDRATION_ERROR;
		set_hydrating(true);
		set_hydrate_node(anchor);
		const instance = _mount(component, {
			...options,
			anchor
		});
		set_hydrating(false);
		return instance;
	} catch (error) {
		if (error instanceof Error && error.message.split("\n").some((line) => line.startsWith("https://svelte.dev/e/"))) throw error;
		if (error !== HYDRATION_ERROR) console.warn("Failed to hydrate: ", error);
		if (options.recover === false) hydration_failed();
		clear_text_content(target);
		set_hydrating(false);
		return mount(component, options);
	} finally {
		set_hydrating(was_hydrating);
		set_hydrate_node(previous_hydrate_node);
	}
}
/**
* @template {Record<string, any>} Exports
* @param {ComponentType<SvelteComponent<any>> | Component<any>} Component
* @param {MountOptions<any, any> & { renderer?: Renderer }} options
* @returns {Exports}
*/
function _mount(Component, options) {
	return _mount_inner(Component, options);
}
/**
* @template {Record<string, any>} Exports
* @param {ComponentType<SvelteComponent<any>> | Component<any>} Component
* @param {MountOptions<any, any> & { renderer?: Renderer }} options
* @returns {Exports}
*/
function _mount_inner(Component, { target, anchor, props = {}, events, context, intro = true, transformError, renderer }) {
	/** @type {Exports} */
	var component = void 0;
	var unmount = component_root(() => {
		var anchor_node = anchor ?? append_child(target, create_anchor());
		new Boundary(anchor_node, { pending: () => {} }, (anchor_node) => {
			push({});
			var ctx = component_context;
			if (context) ctx.c = context;
			if (events)
 /** @type {any} */ props.$$events = events;
			if (hydrating) assign_nodes(anchor_node, null);
			should_intro = intro;
			component = Component(anchor_node, props) || mark_as_component();
			should_intro = true;
			if (hydrating) {
				/** @type {Effect & { nodes: EffectNodes }} */ active_effect.nodes.end = hydrate_node;
				if (hydrate_node === null || node_type(hydrate_node) !== 8 || get_node_value(hydrate_node) !== "]") {
					hydration_mismatch();
					throw HYDRATION_ERROR;
				}
			}
			pop();
		}, transformError);
		var stop_listening = renderer ? null : listen_to_delegated_events(target);
		return () => {
			stop_listening?.();
			if (anchor_node !== anchor) {
				var parent = get_parent_node(anchor_node);
				if (parent) remove_child(parent, anchor_node);
			}
		};
	});
	mounted_components.set(component, unmount);
	return component;
}
/**
* References of the components that were mounted or hydrated.
* Uses a `WeakMap` to avoid memory leaks.
*/
var mounted_components = /* @__PURE__ */ new WeakMap();
/**
* Unmounts a component that was previously mounted using `mount` or `hydrate`.
*
* Since 5.13.0, if `options.outro` is `true`, [transitions](https://svelte.dev/docs/svelte/transition) will play before the component is removed from the DOM.
*
* Returns a `Promise` that resolves after transitions have completed if `options.outro` is true, or immediately otherwise (prior to 5.13.0, returns `void`).
*
* ```js
* import { mount, unmount } from 'svelte';
* import App from './App.svelte';
*
* const app = mount(App, { target: document.body });
*
* // later...
* unmount(app, { outro: true });
* ```
* @param {Record<string, any>} component
* @param {{ outro?: boolean }} [options]
* @returns {Promise<void>}
*/
function unmount(component, options) {
	const fn = mounted_components.get(component);
	if (fn) {
		mounted_components.delete(component);
		return fn(options);
	}
	if (dev_fallback_default) lifecycle_double_unmount();
	return Promise.resolve();
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/hmr.js
/** @import { Effect, TemplateNode } from '#client' */
/**
* @template {(anchor: Comment, props: any) => any} Component
* @param {Component} fn
*/
function hmr(fn) {
	/**
	* @param {TemplateNode} initial_anchor
	* @param {any} props
	*/
	function wrapper(initial_anchor, props) {
		let component = {};
		let instance = {};
		/** @type {Effect} */
		let effect;
		let ran = false;
		let anchor = initial_anchor;
		block(() => {
			if (component === (component = get$1(wrapper[HMR].current))) return;
			if (effect) {
				for (var k in instance) delete instance[k];
				destroy_effect(effect);
			}
			effect = branch(() => {
				anchor = anchor[HMR_ANCHOR] ?? anchor;
				if (ran) set_should_intro(false);
				var result = new.target ? new component(anchor, props) : component(anchor, props);
				if (result) Object.defineProperties(instance, Object.getOwnPropertyDescriptors(result));
				if (ran) set_should_intro(true);
			});
			var inner_nodes = effect.nodes;
			if (inner_nodes) {
				var ae = active_effect;
				if (ae.nodes) {
					ae.nodes.start = inner_nodes.start;
					ae.nodes.end = inner_nodes.end;
				} else ae.nodes = {
					start: inner_nodes.start,
					end: inner_nodes.end,
					a: null,
					t: null
				};
			}
		}, EFFECT_TRANSPARENT);
		ran = true;
		if (hydrating) anchor = hydrate_node;
		return instance;
	}
	wrapper[FILENAME] = fn[FILENAME];
	wrapper[HMR] = {
		fn,
		current: source(fn),
		update: (incoming) => {
			set(wrapper[HMR].current, incoming[HMR].fn);
			incoming[HMR].current = wrapper[HMR].current;
		}
	};
	return wrapper;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/ownership.js
/** @typedef {{ file: string, line: number, column: number }} Location */
/**
* Sets up a validator that
* - traverses the path of a prop to find out if it is allowed to be mutated
* - checks that the binding chain is not interrupted
* @param {Record<string, any>} props
*/
function create_ownership_validator(props) {
	const component = component_context?.function;
	const parent = component_context?.p?.function;
	return {
		/**
		* @param {string} prop
		* @param {any[]} path
		* @param {any} result
		* @param {number} line
		* @param {number} column
		*/
		mutation: (prop, path, result, line, column) => {
			const name = path[0];
			if (is_bound_or_unset(props, name) || !parent) return result;
			/** @type {any} */
			let value = props;
			for (let i = 0; i < path.length - 1; i++) {
				value = value[path[i]];
				if (!value?.[STATE_SYMBOL]) return result;
			}
			const location = sanitize_location(`${component[FILENAME]}:${line}:${column}`);
			ownership_invalid_mutation(name, location, prop, parent[FILENAME]);
			return result;
		},
		/**
		* @param {any} key
		* @param {any} child_component
		* @param {() => any} value
		*/
		binding: (key, child_component, value) => {
			if (!is_bound_or_unset(props, key) && parent && value()?.[STATE_SYMBOL]) ownership_invalid_binding(component[FILENAME], key, child_component[FILENAME], parent[FILENAME]);
		}
	};
}
/**
* @param {Record<string, any>} props
* @param {string} prop_name
*/
function is_bound_or_unset(props, prop_name) {
	const is_entry_props = STATE_SYMBOL in props || LEGACY_PROPS in props;
	return !!get_descriptor(props, prop_name)?.set || is_entry_props && prop_name in props || !(prop_name in props);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/legacy.js
/** @param {Function & { [FILENAME]: string }} target */
function check_target(target) {
	if (target) component_api_invalid_new(target[FILENAME] ?? "a component", target.name);
}
function legacy_api() {
	const component = component_context?.function;
	/** @param {string} method */
	function error(method) {
		component_api_changed(method, component[FILENAME]);
	}
	return {
		$destroy: () => error("$destroy()"),
		$on: () => error("$on(...)"),
		$set: () => error("$set(...)")
	};
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/inspect.js
/**
* @param {() => any[]} get_value
* @param {Function} inspector
* @param {boolean} show_stack
*/
function inspect(get_value, inspector, show_stack = false) {
	validate_effect("$inspect");
	let initial = true;
	let error = UNINITIALIZED;
	eager_effect(() => {
		error = UNINITIALIZED;
		try {
			var value = get_value();
		} catch (e) {
			error = e;
			return;
		}
		var snap = snapshot(value, true, true);
		untrack(() => {
			if (show_stack) {
				inspector(...snap);
				if (!initial) {
					const stack = get_error("$inspect(...)");
					if (stack) {
						console.groupCollapsed("stack trace");
						console.log(stack);
						console.groupEnd();
					}
				}
			} else inspector(initial ? "init" : "update", ...snap);
		});
		initial = false;
	});
	render_effect(() => {
		try {
			get_value();
		} catch {}
		if (error !== UNINITIALIZED) {
			console.error(error);
			error = UNINITIALIZED;
		}
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/async.js
/** @import { TemplateNode, Value } from '#client' */
/** @import { Blocker } from '../../reactivity/async.js' */
/**
* @param {TemplateNode} node
* @param {Blocker[]} blockers
* @param {Array<() => Promise<any>>} expressions
* @param {(anchor: TemplateNode, ...deriveds: Value[]) => void} fn
*/
function async(node, blockers = [], expressions = [], fn) {
	var was_hydrating = hydrating;
	var end = null;
	if (was_hydrating) {
		var start = hydrate_node;
		hydrate_next();
		end = skip_nodes(false);
		assign_nodes(start, end);
	}
	if (expressions.length === 0 && blockers.every((b) => b.settled)) {
		fn(node);
		if (was_hydrating) set_hydrate_node(end);
		return;
	}
	if (was_hydrating) {
		var previous_hydrate_node = hydrate_node;
		set_hydrate_node(end);
	}
	flatten(blockers, [], expressions, (values) => {
		if (was_hydrating) {
			set_hydrating(true);
			set_hydrate_node(previous_hydrate_node);
		}
		try {
			for (const d of values) get$1(d);
			fn(node, ...values);
		} finally {
			if (was_hydrating) set_hydrating(false);
		}
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/validation.js
/**
* @param {Node} anchor
* @param {...(()=>any)[]} args
*/
function validate_snippet_args(anchor, ...args) {
	if (!current_renderer && (typeof anchor !== "object" || !(anchor instanceof Node))) invalid_snippet_arguments();
	for (let arg of args) if (typeof arg !== "function") invalid_snippet_arguments();
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/branches.js
/** @import { Effect, TemplateNode } from '#client' */
/** @import { Renderer } from '../../custom-renderer/types.js' */
/** @import { Batch } from '../../reactivity/batch.js' */
/**
* @typedef {{ effect: Effect, fragment: DocumentFragment }} Branch
*/
/**
* @template Key
*/
var BranchManager = class {
	/** @type {TemplateNode} */
	anchor;
	/** @type {Map<Batch, Key>} */
	#batches = /* @__PURE__ */ new Map();
	/**
	* Map of keys to effects that are currently rendered in the DOM.
	* These effects are visible and actively part of the document tree.
	* Example:
	* ```
	* {#if condition}
	* 	foo
	* {:else}
	* 	bar
	* {/if}
	* ```
	* Can result in the entries `true->Effect` and `false->Effect`
	* @type {Map<Key, Effect>}
	*/
	#onscreen = /* @__PURE__ */ new Map();
	/**
	* Similar to #onscreen with respect to the keys, but contains branches that are not yet
	* in the DOM, because their insertion is deferred.
	* @type {Map<Key, Branch>}
	*/
	#offscreen = /* @__PURE__ */ new Map();
	/**
	* Keys of effects that are currently outroing
	* @type {Set<Key>}
	*/
	#outroing = /* @__PURE__ */ new Set();
	/**
	* Whether to pause (i.e. outro) on change, or destroy immediately.
	* This is necessary for `<svelte:element>`
	*/
	#transition = true;
	/**
	* The renderer that was active when this BranchManager was created.
	* Needed so that #commit can push the correct renderer when doing DOM operations
	* outside of an effect context (e.g. as a batch commit callback).
	* @type {Renderer | null}
	*/
	#renderer = null;
	/**
	* @param {TemplateNode} anchor
	* @param {boolean} transition
	*/
	constructor(anchor, transition = true) {
		this.anchor = anchor;
		this.#transition = transition;
		this.#renderer = current_renderer;
	}
	/**
	* @param {Batch} batch
	*/
	#commit = (batch) => {
		if (!this.#batches.has(batch)) return;
		try {
			var key = this.#batches.get(batch);
			var onscreen = this.#onscreen.get(key);
			if (onscreen) {
				resume_effect(onscreen);
				this.#outroing.delete(key);
			} else {
				var offscreen = this.#offscreen.get(key);
				if (offscreen) {
					resume_effect(offscreen.effect);
					this.#onscreen.set(key, offscreen.effect);
					this.#offscreen.delete(key);
					if (dev_fallback_default)
 /** @type {any} */ get_last_child(offscreen.fragment)[HMR_ANCHOR] = this.anchor;
					remove_node(get_last_child(offscreen.fragment));
					insert_before(this.anchor, offscreen.fragment);
					onscreen = offscreen.effect;
					onscreen.f &= ~EFFECT_OFFSCREEN;
				}
			}
			this.#discard(batch);
			for (const [k, effect] of this.#onscreen) {
				if (k === key || this.#outroing.has(k)) continue;
				const on_destroy = () => {
					if (Array.from(this.#batches.values()).includes(k)) {
						var fragment = create_fragment();
						move_effect(effect, fragment);
						append_child(fragment, create_anchor());
						this.#offscreen.set(k, {
							effect,
							fragment
						});
					} else destroy_effect(effect);
					this.#outroing.delete(k);
					this.#onscreen.delete(k);
				};
				if (this.#transition || !onscreen) {
					this.#outroing.add(k);
					pause_effect(effect, on_destroy, false);
				} else on_destroy();
			}
		} finally {}
	};
	/**
	* @param {Batch} batch
	*/
	#discard = (batch) => {
		for (const b of this.#batches.keys()) if (b === batch || !b.linked) this.#batches.delete(b);
		const keys = Array.from(this.#batches.values());
		for (const [k, branch] of this.#offscreen) if (!keys.includes(k)) {
			destroy_effect(branch.effect);
			this.#offscreen.delete(k);
		}
	};
	/**
	*
	* @param {any} key
	* @param {null | ((target: TemplateNode) => void)} fn
	*/
	ensure(key, fn) {
		var batch = current_batch;
		var defer = should_defer_append();
		if (fn && !this.#onscreen.has(key) && !this.#offscreen.has(key)) {
			if (defer) {
				var fragment = create_fragment();
				var target = create_anchor();
				append_child(fragment, target);
				var effect = branch(() => fn(target));
				effect.f |= EFFECT_OFFSCREEN;
				batch.unskip_new_effect(effect);
				this.#offscreen.set(key, {
					effect,
					fragment
				});
			} else this.#onscreen.set(key, branch(() => fn(this.anchor)));
		}
		this.#batches.set(batch, key);
		if (defer) {
			for (const [k, effect] of this.#onscreen) if (k === key) batch.unskip_effect(effect);
			else batch.skip_effect(effect);
			for (const [k, branch] of this.#offscreen) if (k === key) batch.unskip_effect(branch.effect);
			else batch.skip_effect(branch.effect);
			batch.oncommit(this.#commit);
			batch.ondiscard(this.#discard);
		} else {
			if (hydrating) this.anchor = hydrate_node;
			this.#commit(batch);
		}
	}
};
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/await.js
/** @import { Effect, Source, TemplateNode } from '#client' */
var PENDING = 0;
var THEN = 1;
var CATCH = 2;
/** @typedef {typeof PENDING | typeof THEN | typeof CATCH} AwaitState */
/**
* @template V
* @param {TemplateNode} node
* @param {(() => any)} get_input
* @param {null | ((anchor: Node) => void)} pending_fn
* @param {null | ((anchor: Node, value: Source<V>) => void)} then_fn
* @param {null | ((anchor: Node, error: unknown) => void)} catch_fn
* @returns {void}
*/
function await_block(node, get_input, pending_fn, then_fn, catch_fn) {
	if (hydrating) hydrate_next();
	var runes = is_runes();
	var v = UNINITIALIZED;
	var value = runes ? source(v) : /* @__PURE__ */ mutable_source(v, false, false);
	var error = runes ? source(v) : /* @__PURE__ */ mutable_source(v, false, false);
	value.f |= ASYNC;
	error.f |= ASYNC;
	if (dev_fallback_default) {
		value.label = "{#await ...} value";
		error.label = "{#await ...} error";
	}
	var branches = new BranchManager(node);
	/** The latest run of the block in the real world */
	var current = {};
	/**
	* The latest run of the block in each fork that ran it. Once the fork is committed, that's a run of the real
	* world (and so are its later runs), until a later run in the real world supersedes it (`null`)
	* @type {Map<Batch, {} | null>}
	*/
	var forks = /* @__PURE__ */ new Map();
	/** @param {Batch} batch */
	var commit = (batch) => {
		var run = forks.get(batch);
		if (run) current = run;
		forks.delete(batch);
	};
	/** @param {Batch} batch */
	var discard = (batch) => {
		forks.delete(batch);
	};
	/**
	* @param {{}} run
	* @param {Batch} batch
	*/
	var is_latest = (run, batch) => {
		if (forks.has(batch)) return forks.get(batch) === run;
		if (run !== current) return false;
		for (const [b, r] of forks) if (!b.is_fork && r !== null) return false;
		return true;
	};
	/**
	* The batch that the states of a run in `batch` go into, if they aren't their own batch: the fork, so that they
	* don't show before it's committed — and once it is, the batch it became, so that they land along with the rest
	* of its changes while those are pending (its later runs, too: they replace the states it holds)
	* @param {Batch} batch
	*/
	var owner = (batch) => {
		var target = merge_target(batch);
		return forks.has(batch) && target.linked ? target : null;
	};
	block(() => {
		var effect = active_effect;
		var batch = current_batch;
		var input = get_input();
		var run = {};
		var fork = batch.is_fork && should_defer_append();
		if (fork || forks.has(batch)) {
			forks.set(batch, run);
			batch.oncommit(commit);
			batch.ondiscard(discard);
		}
		if (!fork) {
			for (const b of forks.keys()) if (!b.is_fork && b !== batch) forks.set(b, null);
			current = run;
		}
		/** Whether or not there was a hydration mismatch. Needs to be a `let` or else it isn't treeshaken out */
		let mismatch = hydrating && is_promise(input) === (get_node_value(node) === "[!");
		if (mismatch) {
			set_hydrate_node(skip_nodes());
			set_hydrating(false);
		}
		if (is_promise(input)) {
			var restore = capture();
			var resolved = false;
			var sync = true;
			/**
			* @param {(set: (source: Source, value: any) => void) => void} fn
			*/
			const resolve = (fn) => {
				if ((effect.f & 16384) !== 0 || !is_latest(run, batch)) return;
				if (sync && hydrating) {
					queueMicrotask(() => resolve(fn));
					return;
				}
				resolved = true;
				var target = owner(batch);
				if (sync) {
					try {
						fn(target === null ? internal_set : (source, v) => target.capture(source, v, source.equals(v)));
					} catch (error) {
						invoke_error_boundary(error, effect);
					}
					return;
				}
				if (target !== null) {
					var previous = current_batch;
					restore(target);
					try {
						fn((source, v) => target.capture(source, v, source.equals(v)));
					} catch (error) {
						invoke_error_boundary(error, effect);
					} finally {
						unset_context(false);
						target.flush();
						if (previous?.linked) previous.activate();
					}
					return;
				}
				restore(null);
				if (current_batch === batch) batch.deactivate();
				Batch.ensure();
				try {
					fn(internal_set);
				} catch (error) {
					invoke_error_boundary(error, effect);
				} finally {
					unset_context(false);
					if (!is_flushing_sync) flushSync();
				}
			};
			input.then((v) => {
				resolve((set) => {
					set(value, v);
					branches.ensure(THEN, then_fn && ((target) => then_fn(target, value)));
				});
			}, (e) => {
				resolve((set) => {
					set(error, e);
					branches.ensure(CATCH, catch_fn && ((target) => catch_fn(target, error)));
					if (!catch_fn) throw e;
				});
			});
			sync = false;
			if (hydrating) branches.ensure(PENDING, pending_fn);
			else queue_micro_task(() => {
				if (!resolved) resolve(() => {
					branches.ensure(PENDING, pending_fn);
				});
			});
		} else {
			if (owner(batch) === batch) batch.capture(value, input, value.equals(input));
			else internal_set(value, input);
			branches.ensure(THEN, then_fn && ((target) => then_fn(target, value)));
		}
		if (mismatch) set_hydrating(true);
	}, EFFECT_PRESERVED);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/if.js
/** @import { TemplateNode } from '#client' */
/**
* @param {TemplateNode} node
* @param {(branch: (fn: (anchor: Node) => void, key?: number | false) => void) => void} fn
* @param {boolean} [elseif] True if this is an `{:else if ...}` block rather than an `{#if ...}`, as that affects which transitions are considered 'local'
* @returns {void}
*/
function if_block(node, fn, elseif = false) {
	/** @type {TemplateNode | undefined} */
	var marker;
	if (hydrating) {
		marker = hydrate_node;
		hydrate_next();
	}
	var branches = new BranchManager(node);
	var flags = elseif ? EFFECT_TRANSPARENT : 0;
	/**
	* @param {number | false} key
	* @param {null | ((anchor: Node) => void)} fn
	*/
	function update_branch(key, fn) {
		if (hydrating) {
			var data = read_hydration_instruction(marker);
			if (key !== parseInt(data.substring(1))) {
				var anchor = skip_nodes();
				set_hydrate_node(anchor);
				branches.anchor = anchor;
				set_hydrating(false);
				branches.ensure(key, fn);
				set_hydrating(true);
				return;
			}
		}
		branches.ensure(key, fn);
	}
	block(() => {
		var has_branch = false;
		fn((fn, key = 0) => {
			has_branch = true;
			update_branch(key, fn);
		});
		if (!has_branch) update_branch(-1, null);
	}, flags);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/key.js
/** @import { TemplateNode } from '#client' */
var NAN = Symbol("NaN");
/**
* @template V
* @param {TemplateNode} node
* @param {() => V} get_key
* @param {(anchor: Node) => TemplateNode | void} render_fn
* @returns {void}
*/
function key(node, get_key, render_fn) {
	if (hydrating) hydrate_next();
	var branches = new BranchManager(node);
	var legacy = !is_runes();
	block(() => {
		var key = get_key();
		if (key !== key) key = NAN;
		if (legacy && key !== null && typeof key === "object") key = {};
		branches.ensure(key, render_fn);
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/escaping.js
var ATTR_REGEX = /[&"<]/g;
var CONTENT_REGEX = /[&<]/g;
/**
* @template V
* @param {V} value
* @param {boolean} [is_attr]
*/
function escape_html(value, is_attr) {
	const str = String(value ?? "");
	const pattern = is_attr ? ATTR_REGEX : CONTENT_REGEX;
	pattern.lastIndex = 0;
	let escaped = "";
	let last = 0;
	while (pattern.test(str)) {
		const i = pattern.lastIndex - 1;
		const ch = str[i];
		escaped += str.substring(last, i) + (ch === "&" ? "&amp;" : ch === "\"" ? "&quot;" : "&lt;");
		last = i + 1;
	}
	return escaped + str.substring(last);
}
// node_modules/.pnpm/clsx@2.1.1/node_modules/clsx/dist/clsx.mjs
function r(e) {
	var t, f, n = "";
	if ("string" == typeof e || "number" == typeof e) n += e;
	else if ("object" == typeof e) if (Array.isArray(e)) {
		var o = e.length;
		for (t = 0; t < o; t++) e[t] && (f = r(e[t])) && (n && (n += " "), n += f);
	} else for (f in e) e[f] && (n && (n += " "), n += f);
	return n;
}
function clsx$1() {
	for (var e, t, f = 0, n = "", o = arguments.length; f < o; f++) (e = arguments[f]) && (t = r(e)) && (n && (n += " "), n += t);
	return n;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/shared/attributes.js
/**
* `<div translate={false}>` should be rendered as `<div translate="no">` and _not_
* `<div translate="false">`, which is equivalent to `<div translate="yes">`. There
* may be other odd cases that need to be added to this list in future
* @type {Record<string, Map<any, string>>}
*/
var replacements = { translate: /* @__PURE__ */ new Map([[true, "yes"], [false, "no"]]) };
/**
* @template V
* @param {string} name
* @param {V} value
* @param {boolean} [is_boolean]
* @returns {string}
*/
function attr(name, value, is_boolean = false) {
	if (name === "hidden" && value !== "until-found") is_boolean = true;
	if (value == null || is_boolean && !value && value !== "") return "";
	const normalized = has_own_property.call(replacements, name) && replacements[name].get(value) || value;
	return ` ${name}${is_boolean ? `=""` : `="${escape_html(normalized, true)}"`}`;
}
/**
* Small wrapper around clsx to preserve Svelte's (weird) handling of falsy values.
* TODO Svelte 6 revisit this, and likely turn all falsy values into the empty string (what clsx also does)
* @param  {any} value
*/
function clsx(value) {
	if (typeof value === "object") return clsx$1(value);
	else return value ?? "";
}
var whitespace = [..." 	\n\r\f\xA0\v﻿"];
/**
* @param {any} value
* @param {string | null} [hash]
* @param {Record<string, boolean>} [directives]
* @returns {string | null}
*/
function to_class(value, hash, directives) {
	var classname = value == null ? "" : "" + value;
	if (hash) classname = classname ? classname + " " + hash : hash;
	if (directives) {
		for (var key of Object.keys(directives)) if (directives[key]) classname = classname ? classname + " " + key : key;
		else if (classname.length) {
			var len = key.length;
			var a = 0;
			while ((a = classname.indexOf(key, a)) >= 0) {
				var b = a + len;
				if ((a === 0 || whitespace.includes(classname[a - 1])) && (b === classname.length || whitespace.includes(classname[b]))) classname = (a === 0 ? "" : classname.substring(0, a)) + classname.substring(b + 1);
				else a = b;
			}
		}
	}
	return classname === "" ? null : classname;
}
/**
*
* @param {Record<string,any>} styles
* @param {boolean} important
*/
function append_styles$1(styles, important = false) {
	var separator = important ? " !important;" : ";";
	var css = "";
	for (var key of Object.keys(styles)) {
		var value = styles[key];
		if (value != null && value !== "") css += " " + key + ": " + value + separator;
	}
	return css;
}
/**
* @param {string} name
* @returns {string}
*/
function to_css_name(name) {
	if (name[0] !== "-" || name[1] !== "-") return name.toLowerCase();
	return name;
}
/**
* @param {any} value
* @param {Record<string, any> | [Record<string, any>, Record<string, any>]} [styles]
* @returns {string | null}
*/
function to_style(value, styles) {
	if (styles) {
		var new_style = "";
		/** @type {Record<string,any> | undefined} */
		var normal_styles;
		/** @type {Record<string,any> | undefined} */
		var important_styles;
		if (Array.isArray(styles)) {
			normal_styles = styles[0];
			important_styles = styles[1];
		} else normal_styles = styles;
		if (value) {
			value = String(value).replaceAll(/\/\*.*?\*\//g, "").trim();
			/** @type {boolean | '"' | "'"} */
			var in_str = false;
			var in_apo = 0;
			var in_comment = false;
			var reserved_names = [];
			if (normal_styles) reserved_names.push(...Object.keys(normal_styles).map(to_css_name));
			if (important_styles) reserved_names.push(...Object.keys(important_styles).map(to_css_name));
			var start_index = 0;
			var name_index = -1;
			const len = value.length;
			for (var i = 0; i < len; i++) {
				var c = value[i];
				if (in_comment) {
					if (c === "/" && value[i - 1] === "*") in_comment = false;
				} else if (in_str) {
					if (in_str === c) in_str = false;
				} else if (c === "/" && value[i + 1] === "*") in_comment = true;
				else if (c === "\"" || c === "'") in_str = c;
				else if (c === "(") in_apo++;
				else if (c === ")") in_apo--;
				if (!in_comment && in_str === false && in_apo === 0) {
					if (c === ":" && name_index === -1) name_index = i;
					else if (c === ";" || i === len - 1) {
						if (name_index !== -1) {
							var name = to_css_name(value.substring(start_index, name_index).trim());
							if (!reserved_names.includes(name)) {
								if (c !== ";") i++;
								var property = value.substring(start_index, i).trim();
								new_style += " " + property + ";";
							}
						}
						start_index = i + 1;
						name_index = -1;
					}
				}
			}
		}
		if (normal_styles) new_style += append_styles$1(normal_styles);
		if (important_styles) new_style += append_styles$1(important_styles, true);
		new_style = new_style.trim();
		return new_style === "" ? null : new_style;
	}
	return value == null ? null : String(value);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/css-props.js
/**
* @param {HTMLDivElement | SVGGElement} element
* @param {() => Record<string, string>} get_styles
* @returns {void}
*/
function css_props(element, get_styles) {
	if (hydrating) set_hydrate_node(/* @__PURE__ */ get_first_child(element));
	render_effect(() => {
		var styles = get_styles();
		for (var key in styles) {
			var value = styles[key];
			if (value == null || value === "") style_remove_property(element, key);
			else style_set_property(element, key, value);
		}
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/each.js
/** @import { EachItem, EachOutroGroup, EachState, Effect, EffectNodes, MaybeSource, TemplateNode } from '#client' */
/** @import { Batch } from '../../reactivity/batch.js'; */
/**
* @param {any} _
* @param {number} i
*/
function index(_, i) {
	return i;
}
/**
* Pause multiple effects simultaneously, and coordinate their
* subsequent destruction. Used in each blocks
* @param {EachState} state
* @param {Effect[]} to_destroy
* @param {null | Node} controlled_anchor
*/
function pause_effects(state, to_destroy, controlled_anchor) {
	/** @type {Effect[]} */
	var done = [];
	var length = to_destroy.length;
	/** @type {EachOutroGroup} */
	var group;
	for (var i = 0; i < length; i++) {
		let effect = to_destroy[i];
		pause_effect(effect, () => {
			if (group) {
				group.pending.delete(effect);
				group.done.add(effect);
				if (group.pending.size === 0) {
					var groups = state.outrogroups;
					destroy_effects(state, array_from(group.done));
					groups.delete(group);
					if (groups.size === 0) state.outrogroups = null;
				}
			} else done.push(effect);
		}, false);
	}
	if (done.length === length) {
		var fast_path = controlled_anchor !== null && state.pending.size === 0;
		if (fast_path) {
			var anchor = controlled_anchor;
			var parent_node = get_parent_node(anchor);
			clear_text_content(parent_node);
			append_child(parent_node, anchor);
			state.items.clear();
		}
		destroy_effects(state, to_destroy, !fast_path);
	} else {
		group = {
			pending: new Set(to_destroy),
			done: new Set(done)
		};
		for (const effect of done) group.pending.delete(effect);
		(state.outrogroups ??= /* @__PURE__ */ new Set()).add(group);
	}
}
/**
* @param {EachState} state
* @returns {Set<Effect>}
*/
function selected_effects(state) {
	var selected = /* @__PURE__ */ new Set();
	for (const keys of state.pending.values()) for (const key of keys) selected.add(
		/** @type {EachItem} */
		state.items.get(key).e
	);
	return selected;
}
/**
* @param {EachState} state
* @param {Effect[]} to_destroy
* @param {boolean} remove_dom
*/
function destroy_effects(state, to_destroy, remove_dom = true) {
	var preserved_effects = state.pending.size > 0 ? selected_effects(state) : void 0;
	for (var i = 0; i < to_destroy.length; i++) {
		var e = to_destroy[i];
		if (preserved_effects?.has(e)) {
			e.f |= EFFECT_OFFSCREEN;
			const fragment = create_fragment();
			move_effect(e, fragment);
			if (e !== state.effect.last) {
				link(state, e.prev, e.next);
				link(state, state.effect.last, e);
				link(state, e, null);
			}
		} else destroy_effect(to_destroy[i], remove_dom);
	}
}
/**
* Whether the item is outroing, i.e. `pause_effects` destroys it (or keeps it offscreen) once its outro is done
* @param {EachState} state
* @param {Effect} effect
*/
function is_outroing(state, effect) {
	if (state.outrogroups !== null) {
		for (const group of state.outrogroups) if (group.pending.has(effect) || group.done.has(effect)) return true;
	}
	return false;
}
/** @type {WeakMap<WeakKey, TemplateNode>} */
var offscreen_anchors = /* @__PURE__ */ new WeakMap();
var dom_weak_key = {};
/**
* Returns an anchor node suitable for offscreen rendering.
* When a custom renderer is active, the anchor must have a parent
* (so that `getParent()` works), so we place the text node inside
* a fragment. The result is cached just like the non-renderer path.
* @returns {TemplateNode}
*/
function get_offscreen_anchor() {
	var cached = offscreen_anchors.get(current_renderer ?? dom_weak_key);
	if (cached) return cached;
	var offscreen_anchor = create_anchor();
	if (current_renderer) {
		var fragment = create_fragment();
		append_child(fragment, offscreen_anchor);
	}
	offscreen_anchors.set(current_renderer ?? dom_weak_key, offscreen_anchor);
	return offscreen_anchor;
}
/**
* @template V
* @param {Element | Comment} node The next sibling node, or the parent node if this is a 'controlled' block
* @param {number} flags
* @param {() => V[]} get_collection
* @param {(value: V, index: number) => any} get_key
* @param {(anchor: Node, item: MaybeSource<V>, index: MaybeSource<number>) => void} render_fn
* @param {null | ((anchor: Node) => void)} fallback_fn
* @returns {void}
*/
function each(node, flags, get_collection, get_key, render_fn, fallback_fn = null) {
	var anchor = node;
	/** @type {Map<any, EachItem>} */
	var items = /* @__PURE__ */ new Map();
	if ((flags & 4) !== 0) {
		var parent_node = node;
		anchor = hydrating ? set_hydrate_node(/* @__PURE__ */ get_first_child(parent_node)) : append_child(parent_node, create_anchor());
	}
	if (hydrating) hydrate_next();
	/** @type {Effect | null} */
	var fallback = null;
	var each_array = /* @__PURE__ */ derived_safe_equal(() => {
		var collection = get_collection();
		return is_array(collection) ? collection : collection == null ? [] : array_from(collection);
	});
	if (dev_fallback_default) tag(each_array, "{#each ...}");
	/** @type {Map<Batch, Set<any>>} */
	var pending = /* @__PURE__ */ new Map();
	var first_run = true;
	/**
	* @param {Batch} batch
	*/
	function commit(batch) {
		if ((state.effect.f & 16384) !== 0) return;
		try {
			state.pending.delete(batch);
			var array = get$1(each_array);
			state.fallback = fallback;
			reconcile(state, array, anchor, flags, get_key);
			if (fallback !== null) {
				if (array.length === 0) {
					if ((fallback.f & 33554432) === 0) resume_effect(fallback);
					else {
						fallback.f ^= EFFECT_OFFSCREEN;
						move(fallback, null, anchor);
					}
				} else pause_effect(fallback, () => {
					fallback = null;
				});
			}
		} finally {}
		destroy_unselected();
	}
	/**
	* @param {Batch} batch
	*/
	function discard(batch) {
		state.pending.delete(batch);
		if ((state.effect.f & 16384) === 0) destroy_unselected();
	}
	/**
	* Destroys the offscreen items that no pending batch selects anymore. Offscreen items only exist
	* for the batches that select them: they were created in their view, or kept for them when a
	* commit removed them (see `destroy_effects`). A batch stops selecting an item when it's discarded,
	* or when its block runs again without it. `reconcile` doesn't destroy such an item if it was kept,
	* as kept items are paused, and it leaves paused items alone (taking them to be outroing)
	*/
	function destroy_unselected() {
		/** @type {Set<Effect> | undefined} */
		var selected;
		var effect = state.effect.last;
		while (effect !== null) {
			var prev = effect.prev;
			if ((effect.f & 32) !== 0 && effect !== fallback) {
				if ((effect.f & 33554432) === 0) break;
				selected ??= selected_effects(state);
				if (!selected.has(effect) && !is_outroing(state, effect)) destroy_effect(effect);
			}
			effect = prev;
		}
	}
	/** @type {EachState} */
	var state = {
		effect: block(() => {
			var array = get$1(each_array);
			var length = array.length;
			/** `true` if there was a hydration mismatch. Needs to be a `let` or else it isn't treeshaken out */
			let mismatch = false;
			if (hydrating) {
				if (read_hydration_instruction(anchor) === "[!" !== (length === 0)) {
					anchor = skip_nodes();
					set_hydrate_node(anchor);
					set_hydrating(false);
					mismatch = true;
				}
			}
			var keys = /* @__PURE__ */ new Set();
			var batch = current_batch;
			var defer = should_defer_append();
			for (var index = 0; index < length; index += 1) {
				if (hydrating && node_type(hydrate_node) === 8 && get_node_value(hydrate_node) === "]") {
					anchor = hydrate_node;
					mismatch = true;
					set_hydrating(false);
				}
				var value = array[index];
				var key = get_key(value, index);
				if (dev_fallback_default) {
					var key_again = get_key(value, index);
					if (key !== key_again) each_key_volatile(String(index), String(key), String(key_again));
				}
				var item = first_run ? null : items.get(key);
				if (item) {
					if (item.v) internal_set(item.v, value);
					if (item.i) internal_set(item.i, index);
					if (defer) batch.unskip_effect(item.e);
				} else {
					item = create_item(items, first_run ? anchor : get_offscreen_anchor(), value, key, index, render_fn, flags, get_collection);
					if (!first_run) {
						item.e.f |= EFFECT_OFFSCREEN;
						if (defer) batch.unskip_new_effect(item.e);
					}
					items.set(key, item);
				}
				keys.add(key);
			}
			if (length === 0 && fallback_fn && !fallback) {
				if (first_run) fallback = branch(() => fallback_fn(anchor));
				else {
					fallback = branch(() => fallback_fn(get_offscreen_anchor()));
					fallback.f |= EFFECT_OFFSCREEN;
					if (defer) batch.unskip_new_effect(fallback);
				}
			}
			if (defer && fallback !== null) {
				if (length === 0) batch.unskip_effect(fallback);
				else batch.skip_effect(fallback);
			}
			if (length > keys.size) {
				if (dev_fallback_default) validate_each_keys(array, get_key);
				else each_key_duplicate("", "", "");
			}
			if (hydrating && length > 0) set_hydrate_node(skip_nodes());
			if (!first_run) {
				pending.set(batch, keys);
				if (defer) {
					for (const [key, item] of items) if (!keys.has(key)) batch.skip_effect(item.e);
					batch.oncommit(commit);
					batch.ondiscard(discard);
				} else commit(batch);
			}
			if (mismatch) set_hydrating(true);
			get$1(each_array);
		}),
		flags,
		items,
		pending,
		outrogroups: null,
		fallback
	};
	first_run = false;
	if (hydrating) anchor = hydrate_node;
}
/**
* Skip past any non-branch effects (which could be created with `createSubscriber`, for example) to find the next branch effect
* @param {Effect | null} effect
* @returns {Effect | null}
*/
function skip_to_branch(effect) {
	while (effect !== null && (effect.f & 32) === 0) effect = effect.next;
	return effect;
}
/**
* Add, remove, or reorder items output by an each block as its input changes
* @template V
* @param {EachState} state
* @param {Array<V>} array
* @param {Element | Comment | Text} anchor
* @param {number} flags
* @param {(value: V, index: number) => any} get_key
* @returns {void}
*/
function reconcile(state, array, anchor, flags, get_key) {
	var is_animated = (flags & 8) !== 0;
	var length = array.length;
	var items = state.items;
	var current = skip_to_branch(state.effect.first);
	/** @type {undefined | Set<Effect>} */
	var seen;
	/** @type {Effect | null} */
	var prev = null;
	/** @type {undefined | Set<Effect>} */
	var to_animate;
	/** @type {Effect[]} */
	var matched = [];
	/** @type {Effect[]} */
	var stashed = [];
	/** @type {V} */
	var value;
	/** @type {any} */
	var key;
	/** @type {Effect | undefined} */
	var effect;
	/** @type {number} */
	var i;
	if (is_animated) for (i = 0; i < length; i += 1) {
		value = array[i];
		key = get_key(value, i);
		effect = items.get(key).e;
		if ((effect.f & 33554432) === 0) {
			effect.nodes?.a?.measure();
			(to_animate ??= /* @__PURE__ */ new Set()).add(effect);
		}
	}
	for (i = 0; i < length; i += 1) {
		value = array[i];
		key = get_key(value, i);
		effect = items.get(key).e;
		if (state.outrogroups !== null) for (const group of state.outrogroups) {
			group.pending.delete(effect);
			group.done.delete(effect);
		}
		if ((effect.f & 8192) !== 0) {
			resume_effect(effect);
			if (is_animated) {
				effect.nodes?.a?.unfix();
				(to_animate ??= /* @__PURE__ */ new Set()).delete(effect);
			}
		}
		if ((effect.f & 33554432) !== 0) {
			effect.f ^= EFFECT_OFFSCREEN;
			if (effect === current) move(effect, null, anchor);
			else {
				var next = prev ? prev.next : current;
				if (effect === state.effect.last) state.effect.last = effect.prev;
				if (effect.prev) effect.prev.next = effect.next;
				if (effect.next) effect.next.prev = effect.prev;
				link(state, prev, effect);
				link(state, effect, next);
				move(effect, next, anchor);
				prev = effect;
				matched = [];
				stashed = [];
				current = skip_to_branch(prev.next);
				continue;
			}
		}
		if (effect !== current) {
			if (seen !== void 0 && seen.has(effect)) {
				if (matched.length < stashed.length) {
					var start = stashed[0];
					var j;
					prev = start.prev;
					var a = matched[0];
					var b = matched[matched.length - 1];
					for (j = 0; j < matched.length; j += 1) move(matched[j], start, anchor);
					for (j = 0; j < stashed.length; j += 1) seen.delete(stashed[j]);
					link(state, a.prev, b.next);
					link(state, prev, a);
					link(state, b, start);
					current = start;
					prev = b;
					i -= 1;
					matched = [];
					stashed = [];
				} else {
					seen.delete(effect);
					move(effect, current, anchor);
					link(state, effect.prev, effect.next);
					link(state, effect, prev === null ? state.effect.first : prev.next);
					link(state, prev, effect);
					prev = effect;
				}
				continue;
			}
			matched = [];
			stashed = [];
			while (current !== null && current !== effect) {
				(seen ??= /* @__PURE__ */ new Set()).add(current);
				stashed.push(current);
				current = skip_to_branch(current.next);
			}
			if (current === null) continue;
		}
		if ((effect.f & 33554432) === 0) matched.push(effect);
		prev = effect;
		current = skip_to_branch(effect.next);
	}
	if (state.outrogroups !== null) {
		for (const group of state.outrogroups) if (group.pending.size === 0) {
			destroy_effects(state, array_from(group.done));
			state.outrogroups?.delete(group);
		}
		if (state.outrogroups.size === 0) state.outrogroups = null;
	}
	if (current !== null || seen !== void 0) {
		/** @type {Effect[]} */
		var to_destroy = [];
		if (seen !== void 0) {
			for (effect of seen) if ((effect.f & 8192) === 0) to_destroy.push(effect);
		}
		while (current !== null) {
			if ((current.f & 8192) === 0 && current !== state.fallback) to_destroy.push(current);
			current = skip_to_branch(current.next);
		}
		var destroy_length = to_destroy.length;
		if (destroy_length > 0) {
			var controlled_anchor = (flags & 4) !== 0 && length === 0 ? anchor : null;
			if (is_animated) {
				for (i = 0; i < destroy_length; i += 1) {
					var am = to_destroy[i].nodes?.a;
					am?.measure();
					am?.capture_size();
				}
				for (i = 0; i < destroy_length; i += 1) to_destroy[i].nodes?.a?.set_position();
				for (i = 0; i < destroy_length; i += 1) to_destroy[i].nodes?.a?.set_transform();
			}
			pause_effects(state, to_destroy, controlled_anchor);
		}
	}
	if (is_animated) queue_micro_task(() => {
		if (to_animate === void 0) return;
		for (effect of to_animate) effect.nodes?.a?.apply();
	});
}
/**
* @template V
* @param {Map<any, EachItem>} items
* @param {Node} anchor
* @param {V} value
* @param {unknown} key
* @param {number} index
* @param {(anchor: Node, item: MaybeSource<V>, index: MaybeSource<number>, collection: () => V[]) => void} render_fn
* @param {number} flags
* @param {() => V[]} get_collection
* @returns {EachItem}
*/
function create_item(items, anchor, value, key, index, render_fn, flags, get_collection) {
	var v = (flags & 1) !== 0 ? (flags & 16) === 0 ? /* @__PURE__ */ mutable_source(value, false, false) : source(value) : null;
	var i = (flags & 2) !== 0 ? source(index) : null;
	if (dev_fallback_default && v) v.trace = () => {
		get_collection()[i?.v ?? index];
	};
	return {
		v,
		i,
		e: branch(() => {
			render_fn(anchor, v ?? value, i ?? index, get_collection);
			return () => {
				items.delete(key);
			};
		})
	};
}
/**
* @param {Effect} effect
* @param {Effect | null} next
* @param {Text | Element | Comment} anchor
*/
function move(effect, next, anchor) {
	if (!effect.nodes) return;
	var node = effect.nodes.start;
	var end = effect.nodes.end;
	var dest = next && (next.f & 33554432) === 0 ? next.nodes.start : anchor;
	while (node !== null) {
		var next_node = /* @__PURE__ */ get_next_sibling(node);
		insert_before(dest, node);
		if (node === end) return;
		node = next_node;
	}
}
/**
* @param {EachState} state
* @param {Effect | null} prev
* @param {Effect | null} next
*/
function link(state, prev, next) {
	if (prev === null) state.effect.first = next;
	else prev.next = next;
	if (next === null) state.effect.last = prev;
	else next.prev = prev;
}
/**
* @param {Array<any>} array
* @param {(item: any, index: number) => string} key_fn
* @returns {void}
*/
function validate_each_keys(array, key_fn) {
	const keys = /* @__PURE__ */ new Map();
	const length = array.length;
	for (let i = 0; i < length; i++) {
		const key = key_fn(array[i], i);
		if (keys.has(key)) {
			const a = String(keys.get(key));
			const b = String(i);
			/** @type {string | null} */
			let k = String(key);
			if (k.startsWith("[object ")) k = null;
			each_key_duplicate(a, b, k);
		}
		keys.set(key, i);
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/html.js
/** @import { DevStackEntry, Effect, TemplateNode } from '#client' */
/** @import {} from 'trusted-types' */
/**
* @param {string | null} server_hash
* @param {string | TrustedHTML} value
* @param {[string, number, number] | undefined} loc
*/
function check_hash(server_hash, value, loc) {
	if (!server_hash || server_hash === hash(String(value ?? ""))) return;
	let location;
	if (loc) location = `near ${loc[0]}:${loc[1]}:${loc[2]}`;
	else if (dev_current_component_function?.[FILENAME]) location = `in ${dev_current_component_function[FILENAME]}`;
	hydration_html_changed(sanitize_location(location));
}
/**
* Assigns the location of the `{@html ...}` tag to the top-level elements it created,
* which also prevents the surrounding template from assigning its locations to them
* @param {Effect} effect
* @param {DevStackEntry | null} parent
* @param {[string, number, number]} loc
*/
function assign_locations(effect, parent, loc) {
	if (effect.nodes === null) return;
	/** @type {TemplateNode | null} */
	var node = effect.nodes.start;
	while (node !== null) {
		if (node.nodeType === 1) set_dev_metadata(node, {
			file: loc[0],
			line: loc[1],
			column: loc[2]
		}, parent);
		if (node === effect.nodes.end) break;
		node = /* @__PURE__ */ get_next_sibling(node);
	}
}
/**
* @param {Element | Text | Comment} node
* @param {() => string | TrustedHTML} get_value
* @param {boolean} [is_controlled]
* @param {boolean} [svg]
* @param {boolean} [mathml]
* @param {boolean} [skip_warning]
* @param {[string, number, number]} [location] the filename, line and column of the tag
* @returns {void}
*/
function html(node, get_value, is_controlled = false, svg = false, mathml = false, skip_warning = false, location) {
	var anchor = node;
	var parent = dev_fallback_default ? dev_stack : null;
	/** @type {string | TrustedHTML} */
	var value = "";
	if (is_controlled) {
		var parent_node = node;
		if (hydrating) anchor = set_hydrate_node(/* @__PURE__ */ get_first_child(parent_node));
	}
	template_effect(() => {
		var effect = active_effect;
		if (value === (value = get_value() ?? "")) {
			if (hydrating) hydrate_next();
			return;
		}
		if (is_controlled && !hydrating) {
			effect.nodes = null;
			set_inner_html(parent_node, value);
			if (value !== "") {
				assign_nodes(/* @__PURE__ */ get_first_child(parent_node), get_last_child(parent_node));
				if (dev_fallback_default && location) assign_locations(effect, parent, location);
			}
			return;
		}
		if (effect.nodes !== null) {
			remove_effect_dom(effect.nodes.start, effect.nodes.end);
			effect.nodes = null;
		}
		if (value === "") return;
		if (hydrating) {
			var hash = get_node_value(hydrate_node);
			/** @type {TemplateNode | null} */
			var next = hydrate_next();
			var last = next;
			while (next !== null && (node_type(next) !== 8 || get_node_value(next) !== "")) {
				last = next;
				next = /* @__PURE__ */ get_next_sibling(next);
			}
			if (next === null) {
				hydration_mismatch();
				throw HYDRATION_ERROR;
			}
			if (dev_fallback_default && !skip_warning) check_hash(hash, value, location);
			assign_nodes(hydrate_node, last);
			if (dev_fallback_default && location) assign_locations(effect, parent, location);
			anchor = set_hydrate_node(next);
			return;
		}
		var wrapper = create_element(svg ? "svg" : mathml ? "math" : "template", svg ? NAMESPACE_SVG : mathml ? NAMESPACE_MATHML : void 0);
		set_inner_html(wrapper, value);
		/** @type {DocumentFragment | Element} */
		var node = svg || mathml ? wrapper : /** @type {HTMLTemplateElement} */ wrapper.content;
		assign_nodes(/* @__PURE__ */ get_first_child(node), get_last_child(node));
		if (dev_fallback_default && location) assign_locations(effect, parent, location);
		if (svg || mathml) while (/* @__PURE__ */ get_first_child(node)) insert_before(anchor, /* @__PURE__ */ get_first_child(node));
		else insert_before(anchor, node);
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/slot.js
/**
* @param {Comment} anchor
* @param {Record<string, any>} $$props
* @param {string} name
* @param {Record<string, unknown>} slot_props
* @param {null | ((anchor: Comment) => void)} fallback_fn
* @param {[string, number, number]} [location] the filename, line and column of the slot
*/
function slot(anchor, $$props, name, slot_props, fallback_fn, location) {
	if (hydrating) hydrate_next();
	if ($$props.$$host?.$$shadowRoot) {
		const element = create_element("slot");
		if (name !== "default") set_attribute$1(element, "name", name);
		if (dev_fallback_default && location) set_dev_metadata(element, {
			file: location[0],
			line: location[1],
			column: location[2]
		});
		append(anchor, element);
		if (fallback_fn !== null) {
			const fallback_anchor = create_anchor();
			append_child(element, fallback_anchor);
			fallback_fn(fallback_anchor);
		}
		return;
	}
	var slot_fn = $$props.$$slots?.[name];
	var is_interop = false;
	if (slot_fn === true) {
		slot_fn = $$props[name === "default" ? "children" : name];
		is_interop = true;
	}
	if (slot_fn === void 0) {
		if (fallback_fn !== null) fallback_fn(anchor);
	} else slot_fn(anchor, is_interop ? () => slot_props : slot_props);
}
/**
* @param {Record<string, any>} props
* @returns {Record<string, boolean>}
*/
function sanitize_slots(props) {
	/** @type {Record<string, boolean>} */
	const sanitized = {};
	if (props.children) sanitized.default = true;
	for (const key in props.$$slots) sanitized[key] = true;
	return sanitized;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/shared/validate.js
/**
* @param {() => string} tag_fn
* @returns {void}
*/
function validate_void_dynamic_element(tag_fn) {
	const tag = tag_fn();
	if (tag && is_void(tag)) dynamic_void_element_content(tag);
}
/** @param {() => unknown} tag_fn */
function validate_dynamic_element_tag(tag_fn) {
	const tag = tag_fn();
	if (tag && !(typeof tag === "string")) svelte_element_invalid_this_value();
}
/**
* @param {any} store
* @param {string} name
*/
function validate_store(store, name) {
	if (store != null && typeof store.subscribe !== "function") store_invalid_shape(name);
}
/**
* @template T
* @param {T} snippet
* @param {boolean} [optional]
* @returns {T}
*/
function validate_snippet(snippet, optional = false) {
	if (snippet == null) {
		if (!optional) invalid_snippet_nullish();
	} else if (typeof snippet !== "function" || snippet === Function.prototype.call || snippet === Function.prototype.apply || snippet === Function.prototype.bind) invalid_snippet();
	return snippet;
}
/**
* @template {(...args: any[]) => unknown} T
* @param {T} fn
*/
function prevent_snippet_stringification(fn) {
	fn.toString = () => {
		snippet_without_render_tag();
		return "";
	};
	return fn;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/custom-renderer/containers.js
/** @import { TemplateNode } from '#client' */
/** @import { Renderer } from './types.js' */
/**
* @typedef {{
*   host: Renderer | null;
*   guest: Renderer | null;
*   host_node: TemplateNode;
*   start: TemplateNode;
*   end: TemplateNode;
* }} Crossing
*/
/**
* The crossings rendered into each container, in the order of their content in the container
* @type {Map<unknown, Crossing[]>}
*/
var containers = /* @__PURE__ */ new Map();
/**
* The number of containers with more than one crossing. Only those need syncing
*/
var shared_containers = 0;
var queued = false;
/**
* Registers a crossing whose content (between `start` and `end`) was appended to `container`
* @param {unknown} container
* @param {Crossing} crossing
*/
function add_crossing(container, crossing) {
	var crossings = containers.get(container);
	if (crossings === void 0) {
		containers.set(container, [crossing]);
		return;
	}
	crossings.push(crossing);
	if (crossings.length === 2 && shared_containers++ === 0) set_before_effects(sync_shared_containers);
	if (!queued) {
		queued = true;
		queue_micro_task(() => {
			queued = false;
			sync_shared_containers();
		});
	}
}
/**
* @param {unknown} container
* @param {Crossing} crossing
*/
function remove_crossing(container, crossing) {
	var crossings = containers.get(container);
	crossings.splice(crossings.indexOf(crossing), 1);
	if (crossings.length === 1 && --shared_containers === 0) set_before_effects(null);
	if (crossings.length === 0) containers.delete(container);
}
/**
* Reorders the content of crossings that share a container to match the order of their host nodes,
* which can change without the crossings being recreated (e.g. in a keyed `{#each}` block)
*/
function sync_shared_containers() {
	do {
		var moved = false;
		for (var crossings of containers.values()) if (crossings.length > 1 && sync(crossings)) moved = true;
	} while (moved && shared_containers > 1);
}
/**
* @param {Crossing[]} crossings
* @returns {boolean} whether any content was moved
*/
function sync(crossings) {
	var host = crossings[0].host;
	for (var crossing of crossings) if (crossing.host !== host) return false;
	var previous_renderer = push_renderer(host);
	try {
		/** @type {Map<Crossing, TemplateNode[]>} */
		var paths = /* @__PURE__ */ new Map();
		/**
		* The crossings whose host nodes are in the same tree, by the root of that tree. Host nodes
		* can be in different trees (e.g. one is offscreen while an async batch is pending, or the
		* host renderer has several roots), in which case there's no order between them
		* @type {Map<TemplateNode, Crossing[]>}
		*/
		var trees = /* @__PURE__ */ new Map();
		for (crossing of crossings) {
			var nodes = path(crossing.host_node);
			var tree = trees.get(nodes[0]);
			if (tree === void 0) trees.set(nodes[0], tree = []);
			tree.push(crossing);
			paths.set(crossing, nodes);
		}
		for (tree of trees.values()) tree.sort((a, b) => compare(paths.get(a), paths.get(b)));
		var order = crossings.map((crossing) => {
			var root = paths.get(crossing)[0];
			return trees.get(root).shift();
		});
		if (order.every((crossing, index) => crossing === crossings[index])) return false;
	} finally {
		pop_renderer(previous_renderer);
	}
	previous_renderer = push_renderer(order[0].guest);
	try {
		for (var k = order.length - 2; k >= 0; k--) {
			var next = order[k + 1].start;
			if (/* @__PURE__ */ get_next_sibling(order[k].end) === next) continue;
			var node = order[k].start;
			while (node !== null) {
				var sibling = node === order[k].end ? null : /* @__PURE__ */ get_next_sibling(node);
				insert_before(next, node);
				node = sibling;
			}
		}
	} finally {
		pop_renderer(previous_renderer);
	}
	crossings.splice(0, crossings.length, ...order);
	return true;
}
/**
* The node and its ancestors, starting with the root (uses the current renderer)
* @param {TemplateNode} node
*/
function path(node) {
	/** @type {TemplateNode[]} */
	var nodes = [];
	for (var n = node; n !== null; n = get_parent_node(n)) {
		nodes.push(n);
		if (node_type(n) === 11) break;
	}
	return nodes.reverse();
}
/**
* Compares the positions of two nodes in the same tree, given their paths (uses the current renderer)
* @param {TemplateNode[]} a
* @param {TemplateNode[]} b
*/
function compare(a, b) {
	var i = 0;
	while (i < a.length && i < b.length && a[i] === b[i]) i++;
	if (i === a.length || i === b.length) return 0;
	for (var node = /* @__PURE__ */ get_next_sibling(a[i]); node !== null; node = /* @__PURE__ */ get_next_sibling(node)) if (node === b[i]) return -1;
	return 1;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/custom-renderer/cross.js
/** @import { TemplateNode } from '#client' */
/** @import { Renderer, RendererConnection } from './types.js' */
/**
* Returns `true` if rendering content that belongs to `renderer` at the current
* position means crossing from one renderer into another (DOM is `null`)
* @param {Renderer | null} renderer
*/
function is_crossing(renderer) {
	return current_renderer !== renderer;
}
/**
* Renders content belonging to `renderer` inside content belonging to a different renderer.
*
* The crossing is represented in the host tree by a single host-owned node, so
* that the host can move and remove it like any other node without ever walking
* siblings that belong to another renderer. The guest content is rendered into a
* container owned by `renderer`, between two guest-owned markers.
*
* @template T
* @param {Renderer | null} renderer The renderer the content belongs to (`null` for DOM)
* @param {TemplateNode} anchor An anchor owned by the current (host) renderer
* @param {(anchor: TemplateNode) => T} render
* @returns {T}
*/
function cross(renderer, anchor, render) {
	var host = current_renderer;
	var parent = get_parent_node(anchor);
	/** @type {RendererConnection<unknown, unknown>} */
	var connection;
	if (renderer?.embed) connection = renderer.embed({
		host,
		parent,
		anchor
	});
	else if (host?.host) connection = host.host({
		guest: renderer,
		parent,
		anchor
	});
	else renderer_cannot_cross(renderer === null ? "the DOM" : "a custom renderer", host === null ? "the DOM" : render !== null ? "a different custom renderer" : "a custom renderer");
	var host_node = connection.node ?? create_anchor();
	insert_before(anchor, host_node);
	assign_nodes(host_node, host_node);
	/**
	* The guest-owned markers, set once they are both in the container
	* @type {TemplateNode | null}
	*/
	var start = null;
	/** @type {TemplateNode | null} */
	var end = null;
	/**
	* Stops listening for delegated events on a DOM container
	* @type {(() => void) | null}
	*/
	var stop_listening = null;
	/** @type {T} */
	var result;
	var previous_renderer = push_renderer(renderer);
	try {
		var first = create_anchor();
		var last = create_anchor();
		var container = connection.container;
		append_child(container, first);
		append_child(container, last);
		start = first;
		end = last;
		var crossing = {
			host,
			guest: renderer,
			host_node,
			start,
			end
		};
		add_crossing(container, crossing);
		if (renderer === null) stop_listening = listen_to_delegated_events(container);
		branch(() => {
			result = render(last);
		});
	} finally {
		pop_renderer(previous_renderer);
		teardown(() => {
			if (crossing !== void 0) remove_crossing(container, crossing);
			var previous_renderer = push_renderer(renderer);
			try {
				var node = start;
				while (node !== null) {
					var next = node === end ? null : /* @__PURE__ */ get_next_sibling(node);
					remove_node(node);
					node = next;
				}
			} finally {
				pop_renderer(previous_renderer);
			}
			stop_listening?.();
			connection.destroy?.();
		});
	}
	return result;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/snippet.js
/** @import { Renderer } from '../../custom-renderer/types.js' */
/** @import { Snippet } from 'svelte' */
/** @import { TemplateNode } from '#client' */
/** @import { Getters } from '#shared' */
/**
* @template {(node: TemplateNode, ...args: any[]) => void} SnippetFn
* @param {TemplateNode} node
* @param {() => SnippetFn | null | undefined} get_snippet
* @param {(() => any)[]} args
* @returns {void}
*/
function snippet(node, get_snippet, ...args) {
	var branches = new BranchManager(node);
	block(() => {
		const snippet = get_snippet() ?? null;
		if (dev_fallback_default) validate_snippet(snippet);
		branches.ensure(snippet, snippet && ((anchor) => snippet(anchor, ...args)));
	}, EFFECT_TRANSPARENT);
}
/**
* In development, wrap the snippet function so that it passes validation, and so that the
* correct component context is set for ownership checks
* @param {any} component
* @param {(node: TemplateNode, ...args: any[]) => void} fn
*/
function wrap_snippet(component, fn) {
	const snippet = (node, ...args) => {
		var previous_component_function = dev_current_component_function;
		set_dev_current_component_function(component);
		try {
			return fn(node, ...args);
		} finally {
			set_dev_current_component_function(previous_component_function);
		}
	};
	prevent_snippet_stringification(snippet);
	return snippet;
}
/**
* Wraps a snippet function so that it remembers which renderer it was compiled for
* (`null` for DOM). If it is rendered by a different renderer, the snippet content
* is rendered across a renderer boundary (see `cross`).
* @template {(...args: any[]) => any} T
* @param {Renderer | null} renderer
* @param {T} fn
* @returns {T}
*/
function renderer_snippet(renderer, fn) {
	var wrapped = ((anchor, ...args) => {
		if (is_crossing(renderer)) return cross(renderer, anchor, (anchor) => fn(anchor, ...args));
		return fn(anchor, ...args);
	});
	/** @type {any} */ wrapped.__renderer = renderer;
	return wrapped;
}
/**
* Validates that a snippet can be rendered by a custom renderer. Snippets compiled with
* custom renderer support know which renderer they belong to and can cross renderer
* boundaries; anything else (e.g. snippets from components compiled without the
* `experimental.customRenderer` option) can only be rendered by the DOM.
* @template {((...args: any[]) => void) | null | undefined} T
* @param {T} fn
* @returns {T}
*/
function validate_snippet_renderer(fn) {
	if (fn != null && !has_own_property.call(fn, "__renderer")) snippet_renderer_mismatch();
	return fn;
}
/**
* Create a snippet programmatically
* @template {unknown[]} Params
* @param {(...params: Getters<Params>) => {
*   render: () => string
*   setup?: (element: Element) => void | (() => void)
* }} fn
* @returns {Snippet<Params>}
*/
function createRawSnippet(fn) {
	return (anchor, ...params) => {
		if (current_renderer != null) invalid_snippet_in_custom_renderer();
		var snippet = fn(...params);
		/** @type {Element} */
		var element;
		if (hydrating) {
			element = hydrate_node;
			hydrate_next();
		} else {
			var fragment = create_fragment_from_html(snippet.render().trim());
			element = /* @__PURE__ */ get_first_child(fragment);
			if (dev_fallback_default && (/* @__PURE__ */ get_next_sibling(element) !== null || node_type(element) !== 1)) invalid_raw_snippet_render();
			insert_before(anchor, element);
		}
		if (dev_fallback_default && dev_stack !== null) set_dev_metadata(element, {
			file: dev_stack.file,
			line: dev_stack.line,
			column: dev_stack.column
		});
		const result = snippet.setup?.(element);
		assign_nodes(element, element);
		if (typeof result === "function") teardown(result);
	};
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/svelte-component.js
/** @import { TemplateNode, Dom } from '#client' */
/**
* @template P
* @template {(props: P) => void} C
* @param {TemplateNode} node
* @param {() => C} get_component
* @param {(anchor: TemplateNode, component: C) => Dom | void} render_fn
* @returns {void}
*/
function component(node, get_component, render_fn) {
	/** @type {TemplateNode | undefined} */
	var hydration_start_node;
	if (hydrating) {
		hydration_start_node = hydrate_node;
		hydrate_next();
	}
	var branches = new BranchManager(node);
	block(() => {
		var component = get_component() ?? null;
		if (hydrating) {
			if (read_hydration_instruction(hydration_start_node) === "[" !== (component !== null)) {
				var anchor = skip_nodes();
				set_hydrate_node(anchor);
				branches.anchor = anchor;
				set_hydrating(false);
				branches.ensure(component, component && ((target) => render_fn(target, component)));
				set_hydrating(true);
				return;
			}
		}
		branches.ensure(component, component && ((target) => render_fn(target, component)));
	}, EFFECT_TRANSPARENT);
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/timing.js
var now = (0, () => performance.now());
/** @type {Raf} */
var raf = {
	tick: /** @param {any} _ */ (_) => {
		return requestAnimationFrame(_);
	},
	now: () => now(),
	tasks: /* @__PURE__ */ new Set()
};
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/loop.js
/** @import { TaskCallback, Task, TaskEntry } from '#client' */
/**
* @returns {void}
*/
function run_tasks() {
	const now = raf.now();
	raf.tasks.forEach((task) => {
		if (!task.c(now)) {
			raf.tasks.delete(task);
			task.f();
		}
	});
	if (raf.tasks.size !== 0) raf.tick(run_tasks);
}
/**
* Creates a new task that runs on each raf frame
* until it returns a falsy value or is aborted
* @param {TaskCallback} callback
* @returns {Task}
*/
function loop(callback) {
	/** @type {TaskEntry} */
	let task;
	if (raf.tasks.size === 0) raf.tick(run_tasks);
	return {
		promise: new Promise((fulfill) => {
			raf.tasks.add(task = {
				c: callback,
				f: fulfill
			});
		}),
		abort() {
			raf.tasks.delete(task);
		}
	};
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/transitions.js
/** @import { AnimateFn, Animation, AnimationConfig, EachItem, Effect, EffectNodes, TransitionFn, TransitionManager } from '#client' */
/**
* @param {Element} element
* @param {'introstart' | 'introend' | 'outrostart' | 'outroend'} type
* @returns {void}
*/
function dispatch_event(element, type) {
	without_reactive_context(() => {
		element.dispatchEvent(new CustomEvent(type));
	});
}
/**
* Converts a property to the camel-case format expected by Element.animate(), KeyframeEffect(), and KeyframeEffect.setKeyframes().
* @param {string} style
* @returns {string}
*/
function css_property_to_camelcase(style) {
	if (style === "float") return "cssFloat";
	if (style === "offset") return "cssOffset";
	if (style.startsWith("--")) return style;
	const parts = style.split("-");
	if (parts.length === 1) return parts[0];
	return parts[0] + parts.slice(1).map(
		/** @param {any} word */
		(word) => word[0].toUpperCase() + word.slice(1)
	).join("");
}
/**
* @param {string} css
* @returns {Keyframe}
*/
function css_to_keyframe(css) {
	/** @type {Keyframe} */
	const keyframe = {};
	const parts = css.split(";");
	for (const part of parts) {
		const [property, value] = part.split(":");
		if (!property || value === void 0) break;
		const formatted_property = css_property_to_camelcase(property.trim());
		keyframe[formatted_property] = value.trim();
	}
	return keyframe;
}
/** @param {number} t */
var linear = (t) => t;
/** @type {Effect | null} */
var animation_effect_override = null;
/** @param {Effect | null} v */
function set_animation_effect_override(v) {
	animation_effect_override = v;
}
/**
* Called inside keyed `{#each ...}` blocks (as `$.animation(...)`). This creates an animation manager
* and attaches it to the block, so that moves can be animated following reconciliation.
* @template P
* @param {Element} element
* @param {() => AnimateFn<P | undefined>} get_fn
* @param {(() => P) | null} get_params
*/
function animation(element, get_fn, get_params) {
	var nodes = (animation_effect_override ?? active_effect).nodes;
	/** @type {DOMRect} */
	var from;
	/** @type {DOMRect} */
	var to;
	/** @type {Animation | undefined} */
	var animation;
	/** @type {null | { position: string, width: string, height: string, transform: string }} */
	var original_styles = null;
	/** Captured pre-absolute size, set by `capture_size`, consumed by `set_position`. */
	var frozen_width = "";
	/** Captured pre-absolute size, set by `capture_size`, consumed by `set_position`. */
	var frozen_height = "";
	nodes.a ??= {
		element,
		measure() {
			from = this.element.getBoundingClientRect();
		},
		apply() {
			animation?.abort();
			to = this.element.getBoundingClientRect();
			if (from.left !== to.left || from.right !== to.right || from.top !== to.top || from.bottom !== to.bottom) {
				const options = get_fn()(this.element, {
					from,
					to
				}, get_params?.());
				animation = animate(this.element, options, void 0, 1, () => {}, () => {
					animation?.abort();
					animation = void 0;
				});
			}
		},
		capture_size() {
			original_styles = null;
			if (this.element.getAnimations().length) return;
			var { position, width, height } = getComputedStyle(this.element);
			if (position === "absolute" || position === "fixed") return;
			var style = this.element.style;
			original_styles = {
				position: style.position,
				width: style.width,
				height: style.height,
				transform: style.transform
			};
			frozen_width = width;
			frozen_height = height;
		},
		set_position() {
			if (original_styles === null) return;
			var style = this.element.style;
			style.position = "absolute";
			style.width = frozen_width;
			style.height = frozen_height;
		},
		set_transform() {
			if (original_styles === null) return;
			var to = this.element.getBoundingClientRect();
			if (from.left !== to.left || from.top !== to.top) {
				var style = this.element.style;
				var translate = `translate(${from.left - to.left}px, ${from.top - to.top}px)`;
				style.transform = style.transform ? `${style.transform} ${translate}` : translate;
			}
		},
		unfix() {
			if (original_styles) {
				var style = this.element.style;
				style.position = original_styles.position;
				style.width = original_styles.width;
				style.height = original_styles.height;
				style.transform = original_styles.transform;
			}
		}
	};
	nodes.a.element = element;
}
/**
* Called inside block effects as `$.transition(...)`. This creates a transition manager and
* attaches it to the current effect — later, inside `pause_effect` and `resume_effect`, we
* use this to create `intro` and `outro` transitions.
* @template P
* @param {number} flags
* @param {HTMLElement} element
* @param {() => TransitionFn<P | undefined>} get_fn
* @param {(() => P) | null} get_params
* @returns {void}
*/
function transition(flags, element, get_fn, get_params) {
	var is_intro = (flags & 1) !== 0;
	var is_outro = (flags & 2) !== 0;
	var is_both = is_intro && is_outro;
	var is_global = (flags & 4) !== 0;
	/** @type {'in' | 'out' | 'both'} */
	var direction = is_both ? "both" : is_intro ? "in" : "out";
	/** @type {AnimationConfig | ((opts: { direction: 'in' | 'out' }) => AnimationConfig) | undefined} */
	var current_options;
	var inert = element.inert;
	/**
	* The default overflow style, stashed so we can revert changes during the transition
	* that are necessary to work around a Safari <18 bug
	* TODO 6.0 remove this, if older versions of Safari have died out enough
	*/
	var overflow = element.style.overflow;
	/** @type {Animation | undefined} */
	var intro;
	/** @type {Animation | undefined} */
	var outro;
	function get_options() {
		return without_reactive_context(() => {
			return current_options ??= get_fn()(element, get_params?.() ?? {}, { direction });
		});
	}
	/** @type {TransitionManager} */
	var transition = {
		is_global,
		in() {
			element.inert = inert;
			if (!is_intro) {
				outro?.abort();
				outro?.reset?.();
				return;
			}
			if (!is_outro) intro?.abort();
			intro = animate(element, get_options(), outro, 1, () => {
				dispatch_event(element, "introstart");
			}, () => {
				dispatch_event(element, "introend");
				intro?.abort();
				intro = current_options = void 0;
				element.style.overflow = overflow;
			});
		},
		out(fn) {
			if (!is_outro) {
				fn?.();
				current_options = void 0;
				return;
			}
			element.inert = true;
			outro = animate(element, get_options(), intro, 0, () => {
				dispatch_event(element, "outrostart");
			}, () => {
				dispatch_event(element, "outroend");
				fn?.();
			});
		},
		stop: () => {
			intro?.abort();
			outro?.abort();
		}
	};
	var e = active_effect;
	(e.nodes.t ??= []).push(transition);
	if (is_intro && should_intro) {
		var run = is_global;
		if (!run) {
			var block = e.parent;
			while (block && (block.f & 65536) !== 0) while (block = block.parent) if ((block.f & 16) !== 0) break;
			run = !block || (block.f & 32768) !== 0;
		}
		if (run) effect(() => {
			untrack(() => transition.in());
		});
	}
}
/**
* Animates an element, according to the provided configuration
* @param {Element} element
* @param {AnimationConfig | ((opts: { direction: 'in' | 'out' }) => AnimationConfig)} options
* @param {Animation | undefined} counterpart The corresponding intro/outro to this outro/intro
* @param {number} t2 The target `t` value — `1` for intro, `0` for outro
* @param {(() => void)} on_begin Called just before beginning the animation
* @param {(() => void)} on_finish Called after successfully completing the animation
* @returns {Animation}
*/
function animate(element, options, counterpart, t2, on_begin, on_finish) {
	var is_intro = t2 === 1;
	var aborted = false;
	if (is_function(options)) {
		/** @type {Animation} */
		var a;
		queue_micro_task(() => {
			if (aborted) return;
			a = animate(element, options({ direction: is_intro ? "in" : "out" }), counterpart, t2, on_begin, on_finish);
		});
		return {
			abort: () => {
				aborted = true;
				a?.abort();
			},
			deactivate: () => a?.deactivate(),
			reset: () => a?.reset(),
			t: () => a?.t() ?? 1 - t2
		};
	}
	counterpart?.deactivate();
	const { delay = 0, duration = 0, css, tick, easing = linear } = options ?? {};
	/** @type {globalThis.Animation} */
	var animation;
	var get_t = () => 1 - t2;
	function finish() {
		get_t = () => t2;
		tick?.(t2, 1 - t2);
		on_finish();
	}
	function start() {
		on_begin();
		var t1 = counterpart?.t() ?? 1 - t2;
		counterpart?.abort();
		var delta = t2 - t1;
		var d = duration * Math.abs(delta);
		if (!d) {
			if (css && !is_intro) {
				var keyframe = css_to_keyframe(css(t2, 1 - t2));
				animation = element.animate([keyframe], {
					duration: 0,
					fill: "forwards"
				});
			}
			finish();
			return;
		}
		var keyframes = [];
		/**
		* Whether or not the CSS includes `overflow: hidden`, in which case we need to
		* add it as an inline style to work around a Safari <18 bug
		* TODO 6.0 remove this, if possible
		*/
		var needs_overflow_hidden = false;
		if (css) {
			var n = Math.ceil(d / (1e3 / 60));
			for (var i = 0; i <= n; i += 1) {
				var t = t1 + delta * easing(i / n);
				var styles = css_to_keyframe(css(t, 1 - t));
				keyframes.push(styles);
				needs_overflow_hidden ||= styles.overflow === "hidden";
			}
		}
		if (needs_overflow_hidden)
 /** @type {HTMLElement} */ element.style.overflow = "hidden";
		get_t = () => {
			var time = animation.currentTime;
			return t1 + delta * easing(time / d);
		};
		if (tick) loop(() => {
			if (animation.playState !== "running") return false;
			var t = get_t();
			tick(t, 1 - t);
			return true;
		});
		animation = element.animate(keyframes, {
			duration: d,
			fill: "forwards"
		});
		animation.onfinish = finish;
	}
	if (!duration && !delay) start();
	else queue_micro_task(() => {
		if (aborted) return;
		var keyframes = [];
		if (is_intro && counterpart === void 0) {
			if (tick) tick(0, 1);
			if (css) {
				var styles = css_to_keyframe(css(0, 1));
				keyframes.push(styles, styles);
			}
		}
		animation = element.animate(keyframes, {
			duration: delay,
			fill: "forwards"
		});
		animation.onfinish = () => {
			animation.cancel();
			start();
		};
	});
	return {
		abort: () => {
			aborted = true;
			if (animation) {
				animation.cancel();
				animation.effect = null;
				animation.onfinish = noop;
			}
		},
		deactivate: () => {
			on_finish = noop;
		},
		reset: () => {
			if (t2 === 0) tick?.(1, 0);
		},
		t: () => get_t()
	};
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/svelte-element.js
/** @import { Effect, EffectNodes, TemplateNode } from '#client' */
/**
* @param {Comment | Element} node
* @param {() => string} get_tag
* @param {boolean} is_svg
* @param {undefined | ((element: Element, anchor: Node | null) => void)} render_fn,
* @param {undefined | (() => string)} get_namespace
* @param {undefined | [number, number]} location
* @returns {void}
*/
function element(node, get_tag, is_svg, render_fn, get_namespace, location) {
	let was_hydrating = hydrating;
	if (hydrating) hydrate_next();
	var filename = dev_fallback_default && location && component_context?.function[FILENAME];
	/** @type {null | Element} */
	var element = null;
	if (hydrating && node_type(hydrate_node) === 1) {
		element = hydrate_node;
		hydrate_next();
	}
	var anchor = hydrating ? hydrate_node : node;
	/**
	* We track this so we can set it when changing the element, allowing any
	* `animate:` directive to bind itself to the correct block
	*/
	var parent_effect = active_effect;
	var branches = new BranchManager(anchor, false);
	block(() => {
		const next_tag = get_tag() || null;
		var ns = get_namespace ? get_namespace() : is_svg || next_tag === "svg" ? NAMESPACE_SVG : void 0;
		if (next_tag === null) {
			branches.ensure(null, null);
			set_should_intro(true);
			return;
		}
		branches.ensure(next_tag, (anchor) => {
			if (next_tag) {
				var is_hydrating = hydrating;
				element = hydrating ? element : create_element(next_tag, ns);
				if (dev_fallback_default && location) set_dev_metadata(element, {
					file: filename,
					line: location[0],
					column: location[1]
				});
				if (dev_fallback_default && !current_renderer && (ns == null || ns === "http://www.w3.org/1999/xhtml") && is_svg_tag(next_tag) && create_element(next_tag) instanceof HTMLUnknownElement) svelte_element_invalid_namespace(next_tag);
				assign_nodes(element, element);
				if (render_fn) {
					var tmp_comment = null;
					if (hydrating && is_raw_text_element(next_tag)) append_child(element, tmp_comment = create_comment(""));
					var child_anchor = hydrating ? /* @__PURE__ */ get_first_child(element) : append_child(element, create_anchor());
					if (hydrating) {
						if (child_anchor === null) set_hydrating(false);
						else set_hydrate_node(child_anchor);
					}
					set_animation_effect_override(parent_effect);
					render_fn(element, child_anchor);
					if (tmp_comment) remove_child(element, tmp_comment);
					set_animation_effect_override(null);
				}
				/** @type {Effect & { nodes: EffectNodes }} */ active_effect.nodes.end = element;
				if (!is_hydrating) insert_before(anchor, element);
			}
			if (hydrating) set_hydrate_node(anchor);
		});
		set_should_intro(true);
		return () => {
			if (next_tag) set_should_intro(false);
		};
	}, EFFECT_TRANSPARENT);
	teardown(() => {
		set_should_intro(true);
	});
	if (was_hydrating) {
		set_hydrating(true);
		set_hydrate_node(anchor);
	}
}
/** @param {string} tag */
function is_svg_tag(tag) {
	try {
		return get_prototype_of(create_element(tag, NAMESPACE_SVG)) !== SVGElement.prototype;
	} catch {
		return false;
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/blocks/svelte-head.js
/** @import { TemplateNode } from '#client' */
/**
* @param {string} hash
* @param {(anchor: Node) => void} render_fn
* @returns {void}
*/
function head(hash, render_fn) {
	let previous_hydrate_node = null;
	let was_hydrating = hydrating;
	/** @type {Comment | Text} */
	var anchor;
	if (hydrating) {
		previous_hydrate_node = hydrate_node;
		var head_anchor = /* @__PURE__ */ get_first_child(document.head);
		while (head_anchor !== null && (node_type(head_anchor) !== 8 || get_node_value(head_anchor) !== hash)) head_anchor = /* @__PURE__ */ get_next_sibling(head_anchor);
		if (head_anchor === null) set_hydrating(false);
		else {
			var start = /* @__PURE__ */ get_next_sibling(head_anchor);
			remove_node(head_anchor);
			set_hydrate_node(start);
		}
	}
	if (!hydrating) anchor = append_child(document.head, create_anchor());
	try {
		block(() => {
			var e = branch(() => render_fn(anchor));
			e.f |= HEAD_EFFECT;
			if (!hydrating) {
				if (e.nodes === null) e.nodes = {
					start: anchor,
					end: anchor,
					a: null,
					t: null
				};
				else e.nodes.end = anchor;
			}
		});
	} finally {
		if (was_hydrating) {
			set_hydrating(true);
			set_hydrate_node(previous_hydrate_node);
		}
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/css.js
/**
* @param {Node} anchor
* @param {{ hash: string, code: string }} css
*/
function append_styles(anchor, css) {
	effect(() => {
		anchor = active_effect?.parent?.nodes?.start ?? anchor;
		var root = anchor.getRootNode();
		var target = root.host ? root : /** @type {Document} */ root.head ?? root.ownerDocument.head;
		if (!target.querySelector("#" + css.hash)) {
			const style = create_element("style");
			style.id = css.hash;
			set_text_content(style, css.code);
			append_child(target, style);
			if (dev_fallback_default) register_style(css.hash, style);
		}
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/actions.js
/** @import { ActionPayload } from '#client' */
/**
* @template P
* @param {Element} dom
* @param {(dom: Element, value?: P) => ActionPayload<P>} action
* @param {() => P} [get_value]
* @returns {void}
*/
function action(dom, action, get_value) {
	effect(() => {
		var payload = untrack(() => action(dom, get_value?.()) || {});
		if (get_value && payload?.update) {
			var inited = false;
			/** @type {P} */
			var prev = {};
			render_effect(() => {
				var value = get_value();
				deep_read_state(value);
				if (inited && safe_not_equal(prev, value)) {
					prev = value;
					/** @type {Function} */ payload.update(value);
				}
			});
			inited = true;
		}
		if (payload?.destroy) return () => payload.destroy();
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/attachments.js
/** @import { Effect } from '#client' */
/**
* @param {Element} node
* @param {() => (node: Element) => void} get_fn
*/
function attach(node, get_fn) {
	/** @type {false | undefined | ((node: Element) => void)} */
	var fn = void 0;
	/** @type {Effect | null} */
	var e;
	managed(() => {
		if (fn !== (fn = get_fn())) {
			if (e) {
				destroy_effect(e);
				e = null;
			}
			if (fn) e = branch(() => {
				effect(() => fn(node));
			});
		}
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/class.js
/**
* @param {Element} dom
* @param {boolean | number} is_html
* @param {string | null} value
* @param {string} [hash]
* @param {Record<string, any>} [prev_classes]
* @param {Record<string, any>} [next_classes]
* @returns {Record<string, boolean> | undefined}
*/
function set_class(dom, is_html, value, hash, prev_classes, next_classes) {
	var prev = dom[CLASS_CACHE];
	if (hydrating || prev !== value || prev === void 0 || false) {
		var next_class_name = to_class(value, hash, next_classes);
		if (!hydrating || next_class_name !== get_attribute(dom, "class")) {
			if (next_class_name == null) remove_attribute(dom, "class");
			else if (is_html) dom.className = next_class_name;
			else set_attribute$1(dom, "class", next_class_name);
		}
		/** @type {any} */ dom[CLASS_CACHE] = value;
	} else if (next_classes && prev_classes !== next_classes) for (var key in next_classes) {
		var is_present = !!next_classes[key];
		if (prev_classes == null || is_present !== !!prev_classes[key]) class_list_toggle(dom, key, is_present);
	}
	return next_classes;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/style.js
/**
* @param {Element & ElementCSSInlineStyle} dom
* @param {Record<string, any>} prev
* @param {Record<string, any>} next
* @param {string} [priority]
*/
function update_styles(dom, prev = {}, next, priority) {
	for (var key in next) {
		var value = next[key];
		if (prev[key] !== value) {
			if (next[key] == null) style_remove_property(dom, key);
			else style_set_property(dom, key, value, priority);
		}
	}
}
/**
* @param {Element & ElementCSSInlineStyle} dom
* @param {string | null} value
* @param {Record<string, any> | [Record<string, any>, Record<string, any>]} [prev_styles]
* @param {Record<string, any> | [Record<string, any>, Record<string, any>]} [next_styles]
*/
function set_style(dom, value, prev_styles, next_styles) {
	var prev = dom[STYLE_CACHE];
	if (hydrating || prev !== value || false) {
		var next_style_attr = to_style(value, next_styles);
		if (!hydrating || next_style_attr !== get_attribute(dom, "style")) {
			if (next_style_attr == null) remove_attribute(dom, "style");
			else set_css_text(dom, next_style_attr);
		}
		/** @type {any} */ dom[STYLE_CACHE] = value;
	} else if (next_styles) {
		if (Array.isArray(next_styles)) {
			update_styles(dom, prev_styles?.[0], next_styles[0]);
			update_styles(dom, prev_styles?.[1], next_styles[1], "important");
		} else update_styles(dom, prev_styles, next_styles);
	}
	return next_styles;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/select.js
/** @import { Batch } from '../../../reactivity/batch.js' */
/**
* Sets the `selected` attribute on an option so form reset can restore it.
* @param {HTMLOptionElement} option
* @param {boolean} selected
*/
function set_selected(option, selected) {
	if (current_renderer) {
		set_renderer_property(current_renderer, option, "selected", selected);
		return;
	}
	if (selected) {
		if (!has_attribute(option, "selected")) set_attribute$1(option, "selected", "");
	} else remove_attribute(option, "selected");
}
/**
* Sets the options a form reset should restore. The first call selects
* them if nothing has set a value, later calls leave the current selection alone.
* @param {HTMLSelectElement} select
* @param {any} value
*/
function set_default_select_value(select, value) {
	var mounting = !("__defaultValue" in select);
	if (!mounting && select.__defaultValue === value) return;
	select.__defaultValue = value;
	apply_default_select_value(select, !mounting || "__value" in select);
}
/**
* Marks the options matching `__defaultValue` as selected. Without `preserve`
* a newly matching option gets selected, as an inserted `<option selected>` would.
* @param {HTMLSelectElement} select
* @param {boolean} preserve
*/
function apply_default_select_value(select, preserve) {
	var value = select.__defaultValue;
	var multiple = select.multiple;
	var values = multiple ? value ?? [] : null;
	if (multiple && !is_array(values)) return;
	var index = select.selectedIndex;
	var selected = preserve && multiple ? new Set(select.selectedOptions) : null;
	for (var option of select.options) {
		var option_value = get_option_value(option);
		set_selected(option, multiple ? values.includes(option_value) : is(option_value, value));
	}
	if (!preserve) return;
	if (selected !== null) for (option of select.options) {
		var was_selected = selected.has(option);
		if (option.selected !== was_selected) option.selected = was_selected;
	}
	else if (select.selectedIndex !== index) select.selectedIndex = index;
}
/**
* Selects the correct option(s) (depending on whether this is a multiple select)
* @template V
* @param {HTMLSelectElement} select
* @param {V} value
* @param {boolean} mounting
*/
function select_option(select, value, mounting = false) {
	if (select.multiple) {
		if (value == void 0) return;
		if (!is_array(value)) return select_multiple_invalid_value();
		for (var option of select.options) option.selected = value.includes(get_option_value(option));
		return;
	}
	for (option of select.options) {
		var option_value = get_option_value(option);
		if (is(option_value, value)) {
			option.selected = true;
			return;
		}
	}
	if (!mounting || value !== void 0) select.selectedIndex = -1;
}
/**
* Sets up a mutation observer to sync the current selection
* and default to the dom when the options change, for example
* when they are inside an `#each` block. Called once per `<select>`,
* by the compiled output or by `attribute_effect` for spreads.
* @param {HTMLSelectElement} select
*/
function init_select(select) {
	var observer = new MutationObserver((entries) => {
		if (entries.every(is_selectedcontent_mutation)) return;
		if ("__defaultValue" in select) apply_default_select_value(select, false);
		if ("__value" in select) select_option(select, select.__value);
	});
	observer.observe(select, {
		childList: true,
		subtree: true,
		attributes: true,
		attributeFilter: ["value"]
	});
	teardown(() => {
		observer.disconnect();
	});
}
/**
* @param {HTMLSelectElement} select
* @param {() => unknown} get
* @param {(value: unknown) => void} set
* @returns {void}
*/
function bind_select_value(select, get, set = get) {
	var batches = /* @__PURE__ */ new WeakSet();
	var mounting = true;
	listen_to_event_and_reset_event(select, "change", (is_reset) => {
		var query = is_reset ? "[selected]" : ":checked";
		/** @type {unknown} */
		var value;
		if (select.multiple) value = [].map.call(select.querySelectorAll(query), get_option_value);
		else {
			/** @type {HTMLOptionElement | null} */
			var selected_option = select.querySelector(query) ?? select.querySelector("option:not([disabled])");
			value = selected_option && get_option_value(selected_option);
		}
		set(value);
		select.__value = value;
		if (current_batch !== null) batches.add(current_batch);
	});
	effect(() => {
		var value = get();
		if (select === document.activeElement) {
			if (batches.has(view_batch)) return;
		}
		select_option(select, value, mounting);
		if (mounting && value === void 0) {
			/** @type {HTMLOptionElement | null} */
			var selected_option = select.querySelector(":checked");
			if (selected_option !== null) {
				value = get_option_value(selected_option);
				set(value);
			}
		}
		select.__value = value;
		mounting = false;
	});
}
/** @param {HTMLOptionElement} option */
function get_option_value(option) {
	if ("__value" in option) return option.__value;
	else return option.value;
}
/**
* Returns `true` if the mutation stems from the browser mirroring the selected
* option's content into `<selectedcontent>`, or from us replacing the
* `<selectedcontent>` element with a clone of itself
* @param {MutationRecord} entry
*/
function is_selectedcontent_mutation(entry) {
	if (entry.target.closest("selectedcontent") !== null) return true;
	if (entry.type === "childList") {
		var nodes = [...entry.addedNodes, ...entry.removedNodes];
		return nodes.length > 0 && nodes.every((node) => node.nodeName === "SELECTEDCONTENT");
	}
	return false;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/attributes.js
/** @import { Effect } from '#client' */
/** @import { Blocker } from '../../reactivity/async.js' */
var CLASS = Symbol("class");
var STYLE = Symbol("style");
var IS_CUSTOM_ELEMENT = Symbol("is custom element");
var IS_HTML = Symbol("is html");
var LINK_TAG = IS_XHTML ? "link" : "LINK";
var INPUT_TAG = IS_XHTML ? "input" : "INPUT";
var OPTION_TAG = IS_XHTML ? "option" : "OPTION";
var SELECT_TAG = IS_XHTML ? "select" : "SELECT";
/**
* The value/checked attribute in the template actually corresponds to the defaultValue property, so we need
* to remove it upon hydration to avoid a bug when someone resets the form value.
* @param {HTMLInputElement} input
* @returns {void}
*/
function remove_input_defaults(input) {
	if (!hydrating) return;
	var already_removed = false;
	var remove_defaults = () => {
		if (already_removed) return;
		already_removed = true;
		if (has_attribute(input, "value")) {
			var value = input.value;
			set_attribute(input, "value", null);
			input.value = value;
		}
		if (has_attribute(input, "checked")) {
			var checked = input.checked;
			set_attribute(input, "checked", null);
			input.checked = checked;
		}
	};
	/** @type {any} */ input[FORM_RESET_HANDLER] = remove_defaults;
	queue_micro_task(remove_defaults);
	add_form_reset_listener();
}
/**
* @param {Element} element
* @param {any} value
*/
function set_value(element, value) {
	var attributes = get_attributes(element);
	if (attributes.value === (attributes.value = value ?? void 0) || current_renderer == null && typeof value === "string" && element.value === value) return;
	set_element_value(element, value);
}
/**
* @param {Element} element
* @param {boolean} checked
*/
function set_checked(element, checked) {
	var attributes = get_attributes(element);
	if (attributes.checked === (attributes.checked = checked ?? void 0)) return;
	set_element_checked(element, checked);
}
/**
* Applies the default checked property without influencing the current checked property.
* @param {HTMLInputElement} element
* @param {boolean} checked
*/
function set_default_checked(element, checked) {
	set_element_default_checked(element, checked);
}
/**
* Applies the default value property without influencing the current value property.
* @param {HTMLInputElement | HTMLTextAreaElement} element
* @param {string} value
*/
function set_default_value(element, value) {
	set_element_default_value(element, value);
}
/**
* @param {Element} element
* @param {string} attribute
* @param {string | null} value
* @param {boolean} [skip_warning]
*/
function set_attribute(element, attribute, value, skip_warning) {
	var attributes = get_attributes(element);
	if (hydrating) {
		attributes[attribute] = get_attribute(element, attribute);
		if (attribute === "src" || attribute === "srcset" || attribute === "href" && node_name(element) === LINK_TAG) {
			if (!skip_warning) check_src_in_dev_hydration(element, attribute, value ?? "");
			return;
		}
	}
	var previous = attributes[attribute];
	if (previous === (attributes[attribute] = value)) return;
	if (value == null) remove_attribute(element, attribute);
	else if (typeof value !== "string" && get_setters(element).has(attribute)) element[attribute] = value;
	else if (!(hydrating && (typeof value === "number" || typeof value === "boolean") && previous === String(value))) set_attribute$1(element, attribute, value);
}
/**
* @param {Element} dom
* @param {string} attribute
* @param {string} value
*/
function set_xlink_attribute(dom, attribute, value) {
	dom.setAttributeNS("http://www.w3.org/1999/xlink", attribute, value);
}
/**
* @param {HTMLElement} node
* @param {string} prop
* @param {any} value
*/
function set_custom_element_data(node, prop, value) {
	var previous_reaction = active_reaction;
	var previous_effect = active_effect;
	let was_hydrating = hydrating;
	if (hydrating) set_hydrating(false);
	set_active_reaction(null);
	set_active_effect(null);
	try {
		if (prop !== "style" && (setters_cache.has(get_attribute(node, "is") || node_name(node)) || !customElements || customElements.get(get_attribute(node, "is") || node_name(node).toLowerCase()) ? get_setters(node).has(prop) : value && typeof value === "object")) node[prop] = value;
		else set_attribute(node, prop, value == null ? value : String(value));
	} finally {
		set_active_reaction(previous_reaction);
		set_active_effect(previous_effect);
		if (was_hydrating) set_hydrating(true);
	}
}
/**
* Spreads attributes onto a DOM element, taking into account the currently set attributes
* @param {Element & ElementCSSInlineStyle} element
* @param {Record<string | symbol, any> | undefined} prev
* @param {Record<string | symbol, any>} next New attributes - this function mutates this object
* @param {string} [css_hash]
* @param {boolean} [should_remove_defaults]
* @param {boolean} [skip_warning]
* @returns {Record<string, any>}
*/
function set_attributes(element, prev, next, css_hash, should_remove_defaults = false, skip_warning = false) {
	if (hydrating && should_remove_defaults && node_name(element) === INPUT_TAG) {
		if (!("defaultValue" in next || "defaultChecked" in next)) remove_input_defaults(element);
	}
	var attributes = get_attributes(element);
	var is_custom_element = attributes[IS_CUSTOM_ELEMENT];
	var preserve_attribute_case = !attributes[IS_HTML];
	let is_hydrating_custom_element = hydrating && is_custom_element;
	if (is_hydrating_custom_element) set_hydrating(false);
	var current = prev || {};
	var is_option_element = node_name(element) === OPTION_TAG;
	var is_select_element = node_name(element) === SELECT_TAG;
	try {
		for (var key in prev) if (!(key in next) && key[0] + key[1] !== "$$") next[key] = null;
		if (next.class) next.class = clsx(next.class);
		else if (css_hash || next[CLASS]) next.class = null;
		if (next[STYLE]) next.style ??= null;
		var setters = get_setters(element);
		if (current_renderer == null && node_name(element) === INPUT_TAG && "type" in next && ("value" in next || "__value" in next)) {
			var type = next.type;
			if (type !== current.type || type === void 0 && element.hasAttribute("type")) {
				current.type = type;
				set_attribute(element, "type", type, skip_warning);
			}
		}
		for (const key in next) {
			let value = next[key];
			if (is_option_element && key === "value" && value == null) {
				element.value = element.__value = "";
				current[key] = value;
				continue;
			}
			if (key === "class") {
				set_class(element, current_renderer == null && element.namespaceURI === "http://www.w3.org/1999/xhtml", value, css_hash, prev?.[CLASS], next[CLASS]);
				current[key] = value;
				current[CLASS] = next[CLASS];
				continue;
			}
			if (key === "style") {
				set_style(element, value, prev?.[STYLE], next[STYLE]);
				current[key] = value;
				current[STYLE] = next[STYLE];
				continue;
			}
			var prev_value = current[key];
			if (value === prev_value && !(value === void 0 && has_attribute(element, key))) continue;
			current[key] = value;
			var prefix = key[0] + key[1];
			if (prefix === "$$") continue;
			if (prefix !== "on" && key.length > 2 && prefix.toLowerCase() === "on") continue;
			if (prefix === "on") {
				/** @type {{ capture?: true }} */
				const opts = {};
				const event_handle_key = "$$" + key;
				let event_name = key.slice(2);
				var is_delegated = current_renderer == null && can_delegate_event(event_name);
				if (is_capture_event(event_name)) {
					event_name = event_name.slice(0, -7);
					opts.capture = true;
				}
				if (!is_delegated && prev_value) {
					if (value != null) continue;
					remove_event_listener(element, event_name, current[event_handle_key], opts);
					current[event_handle_key] = null;
				}
				if (is_delegated) {
					delegated(event_name, element, value);
					delegate([event_name]);
				} else if (value != null) {
					/**
					* @this {any}
					* @param {...any} args
					*/
					function handle(...args) {
						current[key].apply(this, args);
					}
					current[event_handle_key] = create_event(event_name, element, handle, opts);
				}
			} else if (key === "style") set_attribute(element, key, value);
			else if (key === "autofocus") {
				if (current_renderer == null) autofocus(element, Boolean(value));
				else if (value) set_attribute$1(element, key, value);
				else remove_attribute(element, key);
			} else if (!is_custom_element && (key === "__value" || key === "value" && value != null)) {
				element.__value = value;
				if (prev_value == null || current_renderer != null || typeof value !== "string" || element.value !== value) set_element_value(element, value);
			} else if (key === "selected" && is_option_element) set_selected(element, value);
			else {
				var name = key;
				if (!preserve_attribute_case) name = normalize_attribute(name);
				var is_default = name === "defaultValue" || name === "defaultChecked";
				if (is_select_element && name === "defaultValue") continue;
				if (value == null && !is_custom_element && !is_default) {
					attributes[key] = null;
					if ((name === "value" || name === "checked") && current_renderer == null) {
						let input = element;
						const use_default = prev === void 0;
						if (name === "value") {
							let previous = input.defaultValue;
							remove_attribute(input, name);
							set_element_default_value(input, previous);
							set_element_value(input, input.__value = use_default ? previous : null);
						} else {
							let previous = input.defaultChecked;
							remove_attribute(input, name);
							set_element_default_checked(input, previous);
							set_element_checked(input, use_default ? previous : false);
						}
					} else {
						remove_attribute(element, key);
						if (name === "value") element.__value = null;
					}
				} else if (is_default && current_renderer != null) {
					if (name === "defaultValue") set_element_default_value(element, value);
					else set_element_default_checked(element, value);
					if (name in attributes) attributes[name] = UNINITIALIZED;
				} else if (is_default || (is_custom_element || typeof value !== "string") && setters.has(name)) {
					element[name] = value;
					if (name in attributes) attributes[name] = UNINITIALIZED;
				} else if (current_renderer != null || typeof value !== "function") set_attribute(element, name, value, skip_warning);
			}
		}
	} finally {
		if (is_hydrating_custom_element) set_hydrating(true);
	}
	return current;
}
/**
* @param {Element & ElementCSSInlineStyle} element
* @param {(...expressions: any) => Record<string | symbol, any>} fn
* @param {Array<() => any>} sync
* @param {Array<() => Promise<any>>} async
* @param {Blocker[]} blockers
* @param {string} [css_hash]
* @param {boolean} [should_remove_defaults]
* @param {boolean} [skip_warning]
*/
function attribute_effect(element, fn, sync = [], async = [], blockers = [], css_hash, should_remove_defaults = false, skip_warning = false) {
	flatten(blockers, sync, async, (values) => {
		/** @type {Record<string | symbol, any> | undefined} */
		var prev = void 0;
		/** @type {Record<symbol, Effect>} */
		var effects = {};
		var is_select = node_name(element) === SELECT_TAG;
		var inited = false;
		managed(() => {
			var next = fn(...values.map(get$1));
			/** @type {Record<string | symbol, any>} */
			var current = set_attributes(element, prev, next, css_hash, should_remove_defaults, skip_warning);
			if (inited && is_select) {
				var select = element;
				if ("defaultValue" in next) set_default_select_value(select, next.defaultValue);
				if ("value" in next) select_option(select, next.value);
			}
			for (let symbol of Object.getOwnPropertySymbols(effects)) if (!next[symbol]) destroy_effect(effects[symbol]);
			for (let symbol of Object.getOwnPropertySymbols(next)) {
				var n = next[symbol];
				if (symbol.description === "@attach" && (!prev || n !== prev[symbol])) {
					if (effects[symbol]) destroy_effect(effects[symbol]);
					effects[symbol] = branch(() => attach(element, () => n));
				}
				current[symbol] = n;
			}
			prev = current;
		});
		if (is_select) {
			var select = element;
			effect(() => {
				var attrs = prev;
				if ("defaultValue" in attrs) set_default_select_value(select, attrs.defaultValue);
				select_option(select, attrs.value, true);
				init_select(select);
			});
		}
		inited = true;
	});
}
/**
*
* @param {Element} element
*/
function get_attributes(element) {
	return element[ATTRIBUTES_CACHE] ??= {
		[IS_CUSTOM_ELEMENT]: node_name(element).includes("-"),
		[IS_HTML]: current_renderer == null && element.namespaceURI === "http://www.w3.org/1999/xhtml"
	};
}
/** @type {Map<string, Set<string>>} */
var setters_cache = /* @__PURE__ */ new Map();
var empty_setters = /* @__PURE__ */ new Set();
/** @param {Element} element */
function get_setters(element) {
	if (current_renderer) return empty_setters;
	var is = get_attribute(element, "is");
	var cache_key = is || node_name(element);
	var setters = setters_cache.get(cache_key);
	if (setters) return setters;
	setters = /* @__PURE__ */ new Set();
	if (!customElements || !(is || cache_key.includes("-")) || customElements.get(is || cache_key.toLowerCase())) setters_cache.set(cache_key, setters);
	var descriptors;
	var proto = element;
	var element_proto = Element.prototype;
	while (element_proto !== proto) {
		descriptors = get_descriptors(proto);
		for (var key in descriptors) if (descriptors[key].set && key !== "innerHTML" && key !== "textContent" && key !== "innerText") setters.add(key);
		proto = get_prototype_of(proto);
	}
	return setters;
}
/**
* @param {any} element
* @param {string} attribute
* @param {string} value
*/
function check_src_in_dev_hydration(element, attribute, value) {
	if (!dev_fallback_default || current_renderer != null) return;
	if (attribute === "srcset" && srcset_url_equal(element, value)) return;
	if (src_url_equal(get_attribute(element, attribute) ?? "", value)) return;
	hydration_attribute_changed(attribute, element.outerHTML.replace(element.innerHTML, element.innerHTML && "..."), String(value));
}
/**
* @param {string} element_src
* @param {string} url
* @returns {boolean}
*/
function src_url_equal(element_src, url) {
	if (element_src === url || current_renderer != null) return true;
	return new URL(element_src, document.baseURI).href === new URL(url, document.baseURI).href;
}
/** @param {string} srcset */
function split_srcset(srcset) {
	return srcset.split(",").map((src) => src.trim().split(" ").filter(Boolean));
}
/**
* @param {HTMLSourceElement | HTMLImageElement} element
* @param {string} srcset
* @returns {boolean}
*/
function srcset_url_equal(element, srcset) {
	if (current_renderer != null) return true;
	var element_urls = split_srcset(element.srcset);
	var urls = split_srcset(srcset);
	return urls.length === element_urls.length && urls.every(([url, width], i) => width === element_urls[i][1] && (src_url_equal(element_urls[i][0], url) || src_url_equal(url, element_urls[i][0])));
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/customizable-select.js
/** @type {boolean | null} */
var supported = null;
/**
* Checks if the browser supports rich HTML content inside `<option>` elements.
* Modern browsers preserve HTML elements inside options, while older browsers
* strip them during parsing, leaving only text content.
* @returns {boolean}
*/
function is_supported() {
	if (supported === null) {
		var select = create_element("select");
		select.innerHTML = create_trusted_html("<option><span>t</span></option>");
		supported = select.firstChild?.firstChild?.nodeType === 1;
	}
	return supported;
}
/**
*
* @param {HTMLElement} element
* @param {(new_element: HTMLElement) => void} update_element
*/
function selectedcontent(element, update_element) {
	if (!is_supported()) return;
	attach(element, () => () => {
		const select = element.closest("select");
		if (!select) return;
		const observer = new MutationObserver((entries) => {
			var selected = false;
			for (const entry of entries) {
				if (entry.target === element) return;
				selected ||= !!entry.target.parentElement?.closest("option")?.selected;
			}
			if (selected) {
				element.replaceWith(element = element.ownerDocument.importNode(element, true));
				update_element(element);
			}
		});
		observer.observe(select, {
			childList: true,
			characterData: true,
			subtree: true
		});
		return () => {
			observer.disconnect();
		};
	});
}
/**
* Handles rich HTML content inside `<option>`, `<optgroup>`, or `<select>` elements with browser-specific branching.
* Modern browsers preserve HTML inside options, while older browsers strip it to text only.
*
* @param {HTMLOptionElement | HTMLOptGroupElement | HTMLSelectElement} element The element to process
* @param {() => void} rich_fn Function to process rich HTML content (modern browsers)
*/
function customizable_select(element, rich_fn) {
	var was_hydrating = hydrating;
	if (!is_supported()) {
		set_hydrating(false);
		element.textContent = "";
		element.append(create_comment(""));
	}
	try {
		rich_fn();
	} finally {
		if (was_hydrating) {
			if (hydrating) reset(element);
			else {
				set_hydrating(true);
				set_hydrate_node(element);
			}
		}
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/document.js
/**
* @param {(activeElement: Element | null) => void} update
* @returns {void}
*/
function bind_active_element(update) {
	listen(document, ["focusin", "focusout"], (event) => {
		if (event && event.type === "focusout" && event.relatedTarget) return;
		without_reactive_context(() => update(document.activeElement));
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/input.js
/** @import { Batch } from '../../../reactivity/batch.js' */
/**
* @param {HTMLInputElement} input
* @param {() => unknown} get
* @param {(value: unknown) => void} set
* @returns {void}
*/
function bind_value(input, get, set = get) {
	var batches = /* @__PURE__ */ new WeakSet();
	listen_to_event_and_reset_event(input, "input", async (is_reset) => {
		if (dev_fallback_default && input.type === "checkbox") bind_invalid_checkbox_value();
		/** @type {any} */
		var value = is_reset ? input.defaultValue : input.value;
		value = is_numberlike_input(input) ? to_number(value) : value;
		set(value);
		if (current_batch !== null) batches.add(current_batch);
		await tick();
		if (value !== (value = get())) {
			var start = input.selectionStart;
			var end = input.selectionEnd;
			var length = input.value.length;
			input.value = value ?? "";
			if (end !== null) {
				var new_length = input.value.length;
				if (start === end && end === length && new_length > length) {
					input.selectionStart = new_length;
					input.selectionEnd = new_length;
				} else {
					input.selectionStart = start;
					input.selectionEnd = Math.min(end, new_length);
				}
			}
		}
	});
	if (hydrating && input.defaultValue !== input.value || untrack(get) == null && input.value) {
		set(is_numberlike_input(input) ? to_number(input.value) : input.value);
		if (current_batch !== null) batches.add(current_batch);
	}
	render_effect(() => {
		if (dev_fallback_default && input.type === "checkbox") bind_invalid_checkbox_value();
		var value = get();
		if (input === document.activeElement) {
			if (batches.has(view_batch)) return;
		}
		if (is_numberlike_input(input) && value === to_number(input.value)) return;
		if (input.type === "date" && !value && !input.value) return;
		if (value !== input.value) input.value = value ?? "";
	});
}
/** @type {Set<HTMLInputElement[]>} */
var pending = /* @__PURE__ */ new Set();
/**
* @param {HTMLInputElement[]} inputs
* @param {null | [number]} group_index
* @param {HTMLInputElement} input
* @param {() => unknown} get
* @param {(value: unknown) => void} set
* @returns {void}
*/
function bind_group(inputs, group_index, input, get, set = get) {
	var is_checkbox = input.getAttribute("type") === "checkbox";
	var binding_group = inputs;
	let hydration_mismatch = false;
	if (group_index !== null) for (var index of group_index) binding_group = binding_group[index] ??= [];
	binding_group.push(input);
	listen_to_event_and_reset_event(input, "change", () => {
		var value = input.__value;
		if (is_checkbox) value = get_binding_group_value(binding_group, value, input.checked);
		set(value);
	}, () => set(is_checkbox ? [] : null));
	render_effect(() => {
		var value = get();
		if (hydrating && input.defaultChecked !== input.checked) {
			hydration_mismatch = true;
			return;
		}
		if (is_checkbox) {
			value = value || [];
			input.checked = value.includes(input.__value);
		} else input.checked = is(input.__value, value);
	});
	teardown(() => {
		var index = binding_group.indexOf(input);
		if (index !== -1) binding_group.splice(index, 1);
	});
	if (!pending.has(binding_group)) {
		pending.add(binding_group);
		queue_micro_task(() => {
			binding_group.sort((a, b) => a.compareDocumentPosition(b) === 4 ? -1 : 1);
			pending.delete(binding_group);
		});
	}
	queue_micro_task(() => {
		if (hydration_mismatch) {
			var value;
			if (is_checkbox) value = get_binding_group_value(binding_group, value, input.checked);
			else value = binding_group.find((input) => input.checked)?.__value;
			set(value);
		}
	});
}
/**
* @param {HTMLInputElement} input
* @param {() => unknown} get
* @param {(value: unknown) => void} set
* @returns {void}
*/
function bind_checked(input, get, set = get) {
	listen_to_event_and_reset_event(input, "change", (is_reset) => {
		set(is_reset ? input.defaultChecked : input.checked);
	});
	if (hydrating && input.defaultChecked !== input.checked || untrack(get) == null) set(input.checked);
	render_effect(() => {
		var value = get();
		input.checked = Boolean(value);
	});
}
/**
* @template V
* @param {Array<HTMLInputElement>} group
* @param {V} __value
* @param {boolean} checked
* @returns {V[]}
*/
function get_binding_group_value(group, __value, checked) {
	/** @type {Set<V>} */
	var value = /* @__PURE__ */ new Set();
	for (var i = 0; i < group.length; i += 1) if (group[i].checked) value.add(group[i].__value);
	if (!checked) value.delete(__value);
	return Array.from(value);
}
/**
* @param {HTMLInputElement} input
*/
function is_numberlike_input(input) {
	var type = input.type;
	return type === "number" || type === "range";
}
/**
* @param {string} value
*/
function to_number(value) {
	return value === "" ? null : +value;
}
/**
* @param {HTMLInputElement} input
* @param {() => FileList | null} get
* @param {(value: FileList | null) => void} set
*/
function bind_files(input, get, set = get) {
	listen_to_event_and_reset_event(input, "change", () => {
		set(input.files);
	}, () => {
		if (typeof DataTransfer === "function") input.files = new DataTransfer().files;
		set(input.files);
	});
	if (hydrating && input.files) set(input.files);
	render_effect(() => {
		input.files = get();
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/media.js
/** @param {TimeRanges} ranges */
function time_ranges_to_array(ranges) {
	var array = [];
	for (var i = 0; i < ranges.length; i += 1) array.push({
		start: ranges.start(i),
		end: ranges.end(i)
	});
	return array;
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {() => number | undefined} get
* @param {(value: number) => void} set
* @returns {void}
*/
function bind_current_time(media, get, set = get) {
	/** @type {number} */
	var raf_id;
	/** @type {number} */
	var value;
	var callback = () => {
		cancelAnimationFrame(raf_id);
		if (!media.paused) raf_id = requestAnimationFrame(callback);
		var next_value = media.currentTime;
		if (value !== next_value) set(value = next_value);
	};
	raf_id = requestAnimationFrame(callback);
	media.addEventListener("timeupdate", callback);
	render_effect(() => {
		var next_value = Number(get());
		if (value !== next_value && !isNaN(next_value)) media.currentTime = value = next_value;
	});
	teardown(() => {
		cancelAnimationFrame(raf_id);
		media.removeEventListener("timeupdate", callback);
	});
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {(array: Array<{ start: number; end: number }>) => void} set
*/
function bind_buffered(media, set) {
	/** @type {{ start: number; end: number; }[]} */
	var current;
	listen(media, [
		"loadedmetadata",
		"progress",
		"timeupdate",
		"seeking"
	], () => {
		var ranges = media.buffered;
		if (!current || current.length !== ranges.length || current.some((range, i) => ranges.start(i) !== range.start || ranges.end(i) !== range.end)) {
			current = time_ranges_to_array(ranges);
			set(current);
		}
	});
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {(array: Array<{ start: number; end: number }>) => void} set
*/
function bind_seekable(media, set) {
	listen(media, ["loadedmetadata"], () => set(time_ranges_to_array(media.seekable)));
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {(array: Array<{ start: number; end: number }>) => void} set
*/
function bind_played(media, set) {
	listen(media, ["timeupdate"], () => set(time_ranges_to_array(media.played)));
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {(seeking: boolean) => void} set
*/
function bind_seeking(media, set) {
	listen(media, ["seeking", "seeked"], () => set(media.seeking));
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {(seeking: boolean) => void} set
*/
function bind_ended(media, set) {
	listen(media, ["timeupdate", "ended"], () => set(media.ended));
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {(ready_state: number) => void} set
*/
function bind_ready_state(media, set) {
	listen(media, [
		"loadedmetadata",
		"loadeddata",
		"canplay",
		"canplaythrough",
		"playing",
		"waiting",
		"emptied"
	], () => set(media.readyState));
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {() => number | undefined} get
* @param {(playback_rate: number) => void} set
*/
function bind_playback_rate(media, get, set = get) {
	effect(() => {
		var value = Number(get());
		if (value !== media.playbackRate && !isNaN(value)) media.playbackRate = value;
	});
	effect(() => {
		listen(media, ["ratechange"], () => {
			set(media.playbackRate);
		});
	});
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {() => boolean | undefined} get
* @param {(paused: boolean) => void} set
*/
function bind_paused(media, get, set = get) {
	var paused = get();
	var update = () => {
		if (paused !== media.paused) set(paused = media.paused);
	};
	listen(media, [
		"play",
		"pause",
		"canplay"
	], update, paused == null);
	effect(() => {
		if ((paused = !!get()) !== media.paused) {
			if (paused) media.pause();
			else media.play().catch((error) => {
				set(paused = true);
				throw error;
			});
		}
	});
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {() => number | undefined} get
* @param {(volume: number) => void} set
*/
function bind_volume(media, get, set = get) {
	var callback = () => {
		set(media.volume);
	};
	if (get() == null) callback();
	listen(media, ["volumechange"], callback, false);
	render_effect(() => {
		var value = Number(get());
		if (value !== media.volume && !isNaN(value)) media.volume = value;
	});
}
/**
* @param {HTMLVideoElement | HTMLAudioElement} media
* @param {() => boolean | undefined} get
* @param {(muted: boolean) => void} set
*/
function bind_muted(media, get, set = get) {
	var callback = () => {
		set(media.muted);
	};
	if (get() == null) callback();
	listen(media, ["volumechange"], callback, false);
	render_effect(() => {
		var value = !!get();
		if (media.muted !== value) media.muted = value;
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/navigator.js
/**
* @param {(online: boolean) => void} update
* @returns {void}
*/
function bind_online(update) {
	listen(window, ["online", "offline"], () => {
		update(navigator.onLine);
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/props.js
/**
* Makes an `export`ed (non-prop) variable available on the `$$props` object
* so that consumers can do `bind:x` on the component.
* @template V
* @param {Record<string, unknown>} props
* @param {string} prop
* @param {V} value
* @returns {void}
*/
function bind_prop(props, prop, value) {
	var desc = get_descriptor(props, prop);
	if (desc && desc.set) {
		props[prop] = value;
		teardown(() => {
			props[prop] = null;
		});
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/size.js
/**
* We create one listener for all elements
* @see {@link https://groups.google.com/a/chromium.org/g/blink-dev/c/z6ienONUb5A/m/F5-VcUZtBAAJ Explanation}
*/
var ResizeObserverSingleton = class ResizeObserverSingleton {
	/** */
	#listeners = /* @__PURE__ */ new WeakMap();
	/** @type {ResizeObserver | undefined} */
	#observer;
	/** @type {ResizeObserverOptions} */
	#options;
	/** @static */
	static entries = /* @__PURE__ */ new WeakMap();
	/** @param {ResizeObserverOptions} options */
	constructor(options) {
		this.#options = options;
	}
	/**
	* @param {Element} element
	* @param {(entry: ResizeObserverEntry) => any} listener
	*/
	observe(element, listener) {
		var listeners = this.#listeners.get(element) || /* @__PURE__ */ new Set();
		listeners.add(listener);
		this.#listeners.set(element, listeners);
		this.#getObserver().observe(element, this.#options);
		return () => {
			var listeners = this.#listeners.get(element);
			listeners.delete(listener);
			if (listeners.size === 0) {
				this.#listeners.delete(element);
				/** @type {ResizeObserver} */ this.#observer.unobserve(element);
			}
		};
	}
	#getObserver() {
		return this.#observer ?? (this.#observer = new ResizeObserver(
			/** @param {any} entries */
			(entries) => {
				for (var entry of entries) {
					ResizeObserverSingleton.entries.set(entry.target, entry);
					for (var listener of this.#listeners.get(entry.target) || []) listener(entry);
				}
			}
		));
	}
};
var resize_observer_content_box = /* @__PURE__ */ new ResizeObserverSingleton({ box: "content-box" });
var resize_observer_border_box = /* @__PURE__ */ new ResizeObserverSingleton({ box: "border-box" });
var resize_observer_device_pixel_content_box = /* @__PURE__ */ new ResizeObserverSingleton({ box: "device-pixel-content-box" });
/**
* @param {Element} element
* @param {'contentRect' | 'contentBoxSize' | 'borderBoxSize' | 'devicePixelContentBoxSize'} type
* @param {(entry: keyof ResizeObserverEntry) => void} set
*/
function bind_resize_observer(element, type, set) {
	var unsub = (type === "contentRect" || type === "contentBoxSize" ? resize_observer_content_box : type === "borderBoxSize" ? resize_observer_border_box : resize_observer_device_pixel_content_box).observe(
		element,
		/** @param {any} entry */
		(entry) => set(entry[type])
	);
	teardown(unsub);
}
/**
* @param {HTMLElement} element
* @param {'clientWidth' | 'clientHeight' | 'offsetWidth' | 'offsetHeight'} type
* @param {(size: number) => void} set
*/
function bind_element_size(element, type, set) {
	var unsub = resize_observer_border_box.observe(element, () => set(element[type]));
	effect(() => {
		untrack(() => set(element[type]));
		return unsub;
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/this.js
/** @import { ComponentContext, Effect } from '#client' */
/**
* @param {any} bound_value
* @param {Element} element_or_component
* @returns {boolean}
*/
function is_bound_this(bound_value, element_or_component) {
	return bound_value === element_or_component || bound_value?.[STATE_SYMBOL] === element_or_component;
}
/**
* @param {any} element_or_component
* @param {(value: unknown, ...parts: unknown[]) => void} update
* @param {(...parts: unknown[]) => unknown} get_value
* @param {() => unknown[]} [get_parts] Set if the this binding is used inside an each block,
* 										returns all the parts of the each block context that are used in the expression
* @returns {void}
*/
function bind_this(element_or_component = mark_as_component(), update, get_value, get_parts) {
	var component_effect = component_context.r;
	var parent = active_effect;
	effect(() => {
		/** @type {unknown[]} */
		var old_parts;
		/** @type {unknown[]} */
		var parts;
		render_effect(() => {
			old_parts = parts;
			parts = get_parts?.() || [];
			untrack(() => {
				if (!is_bound_this(get_value(...parts), element_or_component)) {
					update(element_or_component, ...parts);
					if (old_parts && is_bound_this(get_value(...old_parts), element_or_component)) update(null, ...old_parts);
				}
			});
		});
		return () => {
			let p = parent;
			while (p !== component_effect && p.parent !== null && p.parent.f & 33554432) p = p.parent;
			const teardown = () => {
				if (parts && is_bound_this(get_value(...parts), element_or_component)) update(null, ...parts);
			};
			const original_teardown = p.teardown;
			p.teardown = () => {
				teardown();
				original_teardown?.();
			};
		};
	});
	return element_or_component;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/universal.js
/**
* @param {'innerHTML' | 'textContent' | 'innerText'} property
* @param {HTMLElement} element
* @param {() => unknown} get
* @param {(value: unknown) => void} set
* @returns {void}
*/
function bind_content_editable(property, element, get, set = get) {
	element.addEventListener("input", () => {
		set(element[property]);
	});
	render_effect(() => {
		var value = get();
		if (element[property] !== value) {
			if (value == null) set(element[property]);
			else element[property] = value + "";
		}
	});
}
/**
* @param {string} property
* @param {string} event_name
* @param {Element} element
* @param {(value: unknown) => void} set
* @param {() => unknown} [get]
* @returns {void}
*/
function bind_property(property, event_name, element, set, get) {
	var handler = () => {
		set(element[property]);
	};
	element.addEventListener(event_name, handler);
	if (get) render_effect(() => {
		element[property] = get();
	});
	else handler();
	if (element === document.body || element === window || element === document) teardown(() => {
		element.removeEventListener(event_name, handler);
	});
}
/**
* @param {HTMLElement} element
* @param {(value: unknown) => void} set
* @returns {void}
*/
function bind_focused(element, set) {
	listen(element, ["focus", "blur"], () => {
		set(element === document.activeElement);
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/bindings/window.js
/**
* @param {'x' | 'y'} type
* @param {() => number} get
* @param {(value: number) => void} set
* @returns {void}
*/
function bind_window_scroll(type, get, set = get) {
	var is_scrolling_x = type === "x";
	var target_handler = () => without_reactive_context(() => {
		scrolling = true;
		clearTimeout(timeout);
		timeout = setTimeout(clear, 100);
		set(window[is_scrolling_x ? "scrollX" : "scrollY"]);
	});
	addEventListener("scroll", target_handler, { passive: true });
	var scrolling = false;
	/** @type {ReturnType<typeof setTimeout>} */
	var timeout;
	var clear = () => {
		scrolling = false;
	};
	var first = true;
	render_effect(() => {
		var latest_value = get();
		if (first) first = false;
		else if (!scrolling && latest_value != null) {
			scrolling = true;
			clearTimeout(timeout);
			if (is_scrolling_x) scrollTo(latest_value, window.scrollY);
			else scrollTo(window.scrollX, latest_value);
			timeout = setTimeout(clear, 100);
		}
	});
	effect(target_handler);
	teardown(() => {
		removeEventListener("scroll", target_handler);
	});
}
/**
* @param {'innerWidth' | 'innerHeight' | 'outerWidth' | 'outerHeight'} type
* @param {(size: number) => void} set
*/
function bind_window_size(type, set) {
	listen(window, ["resize"], () => without_reactive_context(() => set(window[type])));
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/legacy/event-modifiers.js
/**
* Substitute for the `trusted` event modifier
* @deprecated
* @param {(event: Event, ...args: Array<unknown>) => void} fn
* @returns {(event: Event, ...args: unknown[]) => void}
*/
function trusted(fn) {
	return function(...args) {
		if (args[0].isTrusted) fn?.apply(this, args);
	};
}
/**
* Substitute for the `self` event modifier
* @deprecated
* @param {(event: Event, ...args: Array<unknown>) => void} fn
* @returns {(event: Event, ...args: unknown[]) => void}
*/
function self(fn) {
	return function(...args) {
		if (args[0].target === this) fn?.apply(this, args);
	};
}
/**
* Substitute for the `stopPropagation` event modifier
* @deprecated
* @param {(event: Event, ...args: Array<unknown>) => void} fn
* @returns {(event: Event, ...args: unknown[]) => void}
*/
function stopPropagation(fn) {
	return function(...args) {
		args[0].stopPropagation();
		return fn?.apply(this, args);
	};
}
/**
* Substitute for the `once` event modifier
* @deprecated
* @param {(event: Event, ...args: Array<unknown>) => void} fn
* @returns {(event: Event, ...args: unknown[]) => void}
*/
function once(fn) {
	var ran = false;
	return function(...args) {
		if (ran) return;
		ran = true;
		return fn?.apply(this, args);
	};
}
/**
* Substitute for the `stopImmediatePropagation` event modifier
* @deprecated
* @param {(event: Event, ...args: Array<unknown>) => void} fn
* @returns {(event: Event, ...args: unknown[]) => void}
*/
function stopImmediatePropagation(fn) {
	return function(...args) {
		args[0].stopImmediatePropagation();
		return fn?.apply(this, args);
	};
}
/**
* Substitute for the `preventDefault` event modifier
* @deprecated
* @param {(event: Event, ...args: Array<unknown>) => void} fn
* @returns {(event: Event, ...args: unknown[]) => void}
*/
function preventDefault(fn) {
	return function(...args) {
		args[0].preventDefault();
		return fn?.apply(this, args);
	};
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/legacy/lifecycle.js
/** @import { ComponentContextLegacy } from '#client' */
/**
* Legacy-mode only: Call `onMount` callbacks and set up `beforeUpdate`/`afterUpdate` effects
* @param {boolean} [immutable]
*/
function init(immutable = false) {
	const context = component_context;
	const callbacks = context.l.u;
	if (!callbacks) return;
	let props = () => deep_read_state(context.s);
	if (immutable) {
		let version = 0;
		let prev = {};
		const d = /* @__PURE__ */ derived(() => {
			let changed = false;
			const props = context.s;
			for (const key in props) if (props[key] !== prev[key]) {
				prev[key] = props[key];
				changed = true;
			}
			if (changed) version++;
			return version;
		});
		props = () => get$1(d);
	}
	if (callbacks.b.length) user_pre_effect(() => {
		observe_all(context, props);
		run_all(callbacks.b);
	});
	user_effect(() => {
		const fns = untrack(() => callbacks.m.map(run));
		return () => {
			for (const fn of fns) if (typeof fn === "function") fn();
		};
	});
	if (callbacks.a.length) user_effect(() => {
		observe_all(context, props);
		run_all(callbacks.a);
	});
}
/**
* Invoke the getter of all signals associated with a component
* so they can be registered to the effect this function is called in.
* @param {ComponentContextLegacy} context
* @param {(() => void)} props
*/
function observe_all(context, props) {
	if (context.l.s) for (const signal of context.l.s) get$1(signal);
	props();
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/legacy/misc.js
/**
* Under some circumstances, imports may be reactive in legacy mode. In that case,
* they should be using `reactive_import` as part of the transformation
* @param {() => any} fn
*/
function reactive_import(fn) {
	var s = source(0);
	return function() {
		if (arguments.length === 1) {
			set(s, get$1(s) + 1);
			return arguments[0];
		} else {
			get$1(s);
			return fn();
		}
	};
}
/**
* @this {any}
* @param {Record<string, unknown>} $$props
* @param {Event} event
* @returns {void}
*/
function bubble_event($$props, event) {
	var events = $$props.$$events?.[event.type];
	for (var fn of is_array(events) ? events.slice() : events == null ? [] : [events]) fn.call(this, event);
}
/**
* Used to simulate `$on` on a component instance when `compatibility.componentApi === 4`
* @param {Record<string, any>} $$props
* @param {string} event_name
* @param {Function} event_callback
*/
function add_legacy_event_listener($$props, event_name, event_callback) {
	$$props.$$events ||= {};
	$$props.$$events[event_name] ||= [];
	$$props.$$events[event_name].push(event_callback);
}
/**
* Used to simulate `$set` on a component instance when `compatibility.componentApi === 4`.
* Needs component accessors so that it can call the setter of the prop. Therefore doesn't
* work for updating props in `$$props` or `$$restProps`.
* @this {Record<string, any>}
* @param {Record<string, any>} $$new_props
*/
function update_legacy_props($$new_props) {
	for (var key in $$new_props) if (key in this) this[key] = $$new_props[key];
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/store/utils.js
/** @import { Readable } from './public' */
/**
* @template T
* @param {Readable<T> | null | undefined} store
* @param {(value: T) => void} run
* @param {(value: T) => void} [invalidate]
* @returns {() => void}
*/
function subscribe_to_store(store, run, invalidate) {
	if (store == null) {
		run(void 0);
		if (invalidate) invalidate(void 0);
		return noop;
	}
	const unsub = untrack(() => store.subscribe(run, invalidate));
	return unsub.unsubscribe ? () => unsub.unsubscribe() : unsub;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/store/shared/index.js
/**
* Get the current value from a store by subscribing and immediately unsubscribing.
*
* @template T
* @param {Readable<T>} store
* @returns {T}
*/
function get(store) {
	let value;
	subscribe_to_store(store, (_) => value = _)();
	return value;
}
/**
* Whether or not the prop currently being read is a store binding, as in
* `<Child bind:x={$y} />`. If it is, we treat the prop as mutable even in
* runes mode, and skip `binding_property_non_reactive` validation
*/
var is_store_binding = false;
var IS_UNMOUNTED = Symbol("unmounted");
/**
* Gets the current value of a store. If the store isn't subscribed to yet, it will create a proxy
* signal that will be updated when the store is. The store references container is needed to
* track reassignments to stores and to track the correct component context.
* @template V
* @param {Store<V> | null | undefined} store
* @param {string} store_name
* @param {StoreReferencesContainer} stores
* @returns {V}
*/
function store_get(store, store_name, stores) {
	const entry = stores[store_name] ??= {
		store: null,
		source: /* @__PURE__ */ mutable_source(void 0),
		unsubscribe: noop
	};
	if (dev_fallback_default) entry.source.label = store_name;
	if (entry.store !== store && !(IS_UNMOUNTED in stores)) {
		entry.unsubscribe();
		entry.store = store ?? null;
		if (store == null) {
			entry.source.v = void 0;
			entry.unsubscribe = noop;
		} else {
			var is_synchronous_callback = true;
			entry.unsubscribe = subscribe_to_store(store, (v) => {
				if (is_synchronous_callback) entry.source.v = v;
				else set(entry.source, v);
			});
			is_synchronous_callback = false;
		}
	}
	if (store && IS_UNMOUNTED in stores) return get(store);
	return get$1(entry.source);
}
/**
* Unsubscribe from a store if it's not the same as the one in the store references container.
* We need this in addition to `store_get` because someone could unsubscribe from a store but
* then never subscribe to the new one (if any), causing the subscription to stay open wrongfully.
* @param {Store<any> | null | undefined} store
* @param {string} store_name
* @param {StoreReferencesContainer} stores
*/
function store_unsub(store, store_name, stores) {
	/** @type {StoreReferencesContainer[''] | undefined} */
	let entry = stores[store_name];
	if (entry && entry.store !== store) {
		entry.unsubscribe();
		entry.unsubscribe = noop;
	}
	return store;
}
/**
* Sets the new value of a store and returns that value.
* @template V
* @param {Store<V>} store
* @param {V} value
* @returns {V}
*/
function store_set(store, value) {
	update_with_flag(store, value);
	return value;
}
/**
* @param {StoreReferencesContainer} stores
* @param {string} store_name
*/
function invalidate_store(stores, store_name) {
	var entry = stores[store_name];
	if (entry.store !== null) store_set(entry.store, entry.source.v);
}
/**
* Unsubscribes from all auto-subscribed stores on destroy
* @returns {[StoreReferencesContainer, ()=>void]}
*/
function setup_stores() {
	/** @type {StoreReferencesContainer} */
	const stores = {};
	function cleanup() {
		teardown(() => {
			for (var store_name in stores) stores[store_name].unsubscribe();
			define_property(stores, IS_UNMOUNTED, {
				enumerable: false,
				value: true
			});
		});
	}
	return [stores, cleanup];
}
/**
* @param {Store<V>} store
* @param {V} value
* @template V
*/
function update_with_flag(store, value) {
	try {
		store.set(value);
	} finally {}
}
/**
* Updates a store with a new value.
* @param {Store<V>} store  the store to update
* @param {any} expression  the expression that mutates the store
* @param {V} new_value  the new store value
* @template V
*/
function store_mutate(store, expression, new_value) {
	update_with_flag(store, new_value);
	return expression;
}
/**
* @param {Store<number>} store
* @param {number} store_value
* @param {1 | -1} [d]
* @returns {number}
*/
function update_store(store, store_value, d = 1) {
	update_with_flag(store, store_value + d);
	return store_value;
}
/**
* @param {Store<number>} store
* @param {number} store_value
* @param {1 | -1} [d]
* @returns {number}
*/
function update_pre_store(store, store_value, d = 1) {
	const value = store_value + d;
	update_with_flag(store, value);
	return value;
}
/**
* Called inside prop getters to communicate that the prop is a store binding
*/
function mark_store_binding() {
	is_store_binding = true;
}
/**
* Returns a tuple that indicates whether `fn()` reads a prop that is a store binding.
* Used to prevent `binding_property_non_reactive` validation false positives and
* ensure that these props are treated as mutable even in runes mode
* @template T
* @param {() => T} fn
* @returns {[T, boolean]}
*/
function capture_store_binding(fn) {
	var previous_is_store_binding = is_store_binding;
	try {
		is_store_binding = false;
		return [fn(), is_store_binding];
	} finally {
		is_store_binding = previous_is_store_binding;
	}
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/reactivity/props.js
/** @import { Derived, Effect, Source } from './types.js' */
/**
* @param {((value?: number) => number)} fn
* @param {1 | -1} [d]
* @returns {number}
*/
function update_prop(fn, d = 1) {
	const value = fn();
	fn(value + d);
	return value;
}
/**
* @param {((value?: number) => number)} fn
* @param {1 | -1} [d]
* @returns {number}
*/
function update_pre_prop(fn, d = 1) {
	const value = fn() + d;
	fn(value);
	return value;
}
/**
* The proxy handler for rest props (i.e. `const { x, ...rest } = $props()`).
* Is passed the full `$$props` object and excludes the named props.
* @type {ProxyHandler<{ props: Record<string | symbol, unknown>, exclude: Set<string | symbol>, name?: string }>}}
*/
var rest_props_handler = {
	get(target, key) {
		if (target.exclude.has(key)) return;
		return target.props[key];
	},
	set(target, key) {
		if (dev_fallback_default) props_rest_readonly(`${target.name}.${String(key)}`);
		return false;
	},
	getOwnPropertyDescriptor(target, key) {
		if (target.exclude.has(key)) return;
		if (key in target.props) return {
			enumerable: true,
			configurable: true,
			value: target.props[key]
		};
	},
	has(target, key) {
		if (target.exclude.has(key)) return false;
		return key in target.props;
	},
	ownKeys(target) {
		return Reflect.ownKeys(target.props).filter((key) => !target.exclude.has(key));
	}
};
/**
* @param {Record<string, unknown>} props
* @param {Set<string>} exclude
* @param {string} [name]
* @returns {Record<string, unknown>}
*/
/*#__NO_SIDE_EFFECTS__*/
function rest_props(props, exclude, name) {
	return new Proxy(dev_fallback_default ? {
		props,
		exclude,
		name
	} : {
		props,
		exclude
	}, rest_props_handler);
}
/**
* The proxy handler for legacy $$restProps and $$props
* @type {ProxyHandler<{ props: Record<string | symbol, unknown>, exclude: Array<string | symbol>, special: Record<string | symbol, (v?: unknown) => unknown>, version: Source<number>, parent_effect: Effect }>}}
*/
var legacy_rest_props_handler = {
	get(target, key) {
		if (target.exclude.includes(key)) return;
		get$1(target.version);
		return key in target.special ? target.special[key]() : target.props[key];
	},
	set(target, key, value) {
		if (!(key in target.special)) {
			var previous_effect = active_effect;
			try {
				set_active_effect(target.parent_effect);
				/** @type {Record<string, (v?: unknown) => unknown>} */
				target.special[key] = prop({ get [key]() {
					return target.props[key];
				} }, key, 4);
			} finally {
				set_active_effect(previous_effect);
			}
		}
		target.special[key](value);
		update(target.version);
		return true;
	},
	getOwnPropertyDescriptor(target, key) {
		if (target.exclude.includes(key)) return;
		if (key in target.props) return {
			enumerable: true,
			configurable: true,
			value: target.props[key]
		};
	},
	deleteProperty(target, key) {
		if (target.exclude.includes(key)) return true;
		target.exclude.push(key);
		update(target.version);
		return true;
	},
	has(target, key) {
		if (target.exclude.includes(key)) return false;
		return key in target.props;
	},
	ownKeys(target) {
		return Reflect.ownKeys(target.props).filter((key) => !target.exclude.includes(key));
	}
};
/**
* @param {Record<string, unknown>} props
* @param {string[]} exclude
* @returns {Record<string, unknown>}
*/
function legacy_rest_props(props, exclude) {
	return new Proxy({
		props,
		exclude,
		special: {},
		version: source(0),
		parent_effect: active_effect
	}, legacy_rest_props_handler);
}
/**
* The proxy handler for spread props. Handles the incoming array of props
* that looks like `() => { dynamic: props }, { static: prop }, ..` and wraps
* them so that the whole thing is passed to the component as the `$$props` argument.
* @type {ProxyHandler<{ props: Array<Record<string | symbol, unknown> | (() => Record<string | symbol, unknown>)> }>}}
*/
var spread_props_handler = {
	get(target, key) {
		let i = target.props.length;
		while (i--) {
			let p = target.props[i];
			if (is_function(p)) p = p();
			if (typeof p === "object" && p !== null && key in p) return p[key];
		}
	},
	set(target, key, value) {
		let i = target.props.length;
		while (i--) {
			let p = target.props[i];
			if (is_function(p)) p = p();
			const desc = get_descriptor(p, key);
			if (desc && desc.set) {
				desc.set(value);
				return true;
			}
		}
		return false;
	},
	getOwnPropertyDescriptor(target, key) {
		let i = target.props.length;
		while (i--) {
			let p = target.props[i];
			if (is_function(p)) p = p();
			if (typeof p === "object" && p !== null && key in p) {
				const descriptor = get_descriptor(p, key);
				if (descriptor && !descriptor.configurable) descriptor.configurable = true;
				return descriptor;
			}
		}
	},
	has(target, key) {
		if (key === STATE_SYMBOL || key === LEGACY_PROPS) return false;
		for (let p of target.props) {
			if (is_function(p)) p = p();
			if (p != null && key in p) return true;
		}
		return false;
	},
	ownKeys(target) {
		/** @type {Array<string | symbol>} */
		const keys = [];
		for (let p of target.props) {
			if (is_function(p)) p = p();
			if (!p) continue;
			for (const key in p) if (!keys.includes(key)) keys.push(key);
			for (const key of Object.getOwnPropertySymbols(p)) if (!keys.includes(key)) keys.push(key);
		}
		return keys;
	}
};
/**
* @param {Array<Record<string, unknown> | (() => Record<string, unknown>)>} props
* @returns {any}
*/
function spread_props(...props) {
	return new Proxy({ props }, spread_props_handler);
}
/**
* This function is responsible for synchronizing a possibly bound prop with the inner component state.
* It is used whenever the compiler sees that the component writes to the prop, or when it has a default prop_value.
* @template V
* @param {Record<string, unknown>} props
* @param {string} key
* @param {number} flags
* @param {V | (() => V)} [fallback]
* @returns {(() => V | ((arg: V) => V) | ((arg: V, mutation: boolean) => V))}
*/
function prop(props, key, flags, fallback) {
	var runes = true;
	var bindable = (flags & 8) !== 0;
	var lazy = (flags & 16) !== 0;
	var fallback_value = fallback;
	var fallback_dirty = true;
	var fallback_signal = void 0;
	var get_fallback = () => {
		if (lazy && runes) {
			fallback_signal ??= /* @__PURE__ */ derived(fallback);
			return get$1(fallback_signal);
		}
		if (fallback_dirty) {
			fallback_dirty = false;
			fallback_value = lazy ? untrack(fallback) : fallback;
		}
		return fallback_value;
	};
	/** @type {((v: V) => void) | undefined} */
	let setter;
	if (bindable) {
		var is_entry_props = STATE_SYMBOL in props || LEGACY_PROPS in props;
		setter = get_descriptor(props, key)?.set ?? (is_entry_props && key in props ? (v) => props[key] = v : void 0);
	}
	/** @type {V} */
	var initial_value;
	var is_store_sub = false;
	if (bindable) [initial_value, is_store_sub] = capture_store_binding(() => props[key]);
	else initial_value = props[key];
	if (initial_value === void 0 && fallback !== void 0) {
		initial_value = get_fallback();
		if (setter) {
			if (runes) props_invalid_value(key);
			setter(initial_value);
		}
	}
	/** @type {() => V} */
	var getter;
	if (runes) getter = () => {
		var value = props[key];
		if (value === void 0) return get_fallback();
		fallback_dirty = true;
		return value;
	};
	else getter = () => {
		var value = props[key];
		if (value !== void 0) fallback_value = void 0;
		return value === void 0 ? fallback_value : value;
	};
	if (runes && (flags & 4) === 0) return getter;
	if (setter) {
		var legacy_parent = props.$$legacy;
		return (function(value, mutation) {
			if (arguments.length > 0) {
				if (!runes || !mutation || legacy_parent || is_store_sub)
 /** @type {Function} */ setter(mutation ? getter() : value);
				return value;
			}
			return getter();
		});
	}
	var overridden = false;
	var d = ((flags & 1) !== 0 ? derived : derived_safe_equal)(() => {
		overridden = false;
		return getter();
	});
	if (dev_fallback_default) d.label = key;
	if (bindable) get$1(d);
	var parent_effect = active_effect;
	return (function(value, mutation) {
		if (arguments.length > 0) {
			const new_value = mutation ? get$1(d) : runes && bindable ? proxy(value) : value;
			set(d, new_value);
			overridden = true;
			if (fallback_value !== void 0) fallback_value = new_value;
			return value;
		}
		if (is_destroying_effect && overridden || (parent_effect.f & 16384) !== 0) return d.v;
		return get$1(d);
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/validate.js
/** @import { Blocker } from './reactivity/async.js' */
/**
* @param {string} binding
* @param {Blocker[]} blockers
* @param {() => Record<string, any>} get_object
* @param {() => string} get_property
* @param {number} line
* @param {number} column
*/
function validate_binding(binding, blockers, get_object, get_property, line, column) {
	run_after_blockers(blockers, () => {
		var warned = false;
		var filename = dev_current_component_function?.[FILENAME];
		render_effect(() => {
			if (warned) return;
			var [object, is_store_sub] = capture_store_binding(get_object);
			if (is_store_sub) return;
			var property = get_property();
			var ran = false;
			var effect = render_effect(() => {
				if (ran) return;
				object[property];
			});
			ran = true;
			if (effect.edges === null) {
				var location = `${filename}:${line}:${column}`;
				binding_property_non_reactive(binding, location);
				warned = true;
			}
		});
	});
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/legacy/legacy-client.js
/** @import { ComponentConstructorOptions, ComponentType, SvelteComponent, Component } from 'svelte' */
/**
* Takes the same options as a Svelte 4 component and the component function and returns a Svelte 4 compatible component.
*
* @deprecated Use this only as a temporary solution to migrate your imperative component code to Svelte 5.
*
* @template {Record<string, any>} Props
* @template {Record<string, any>} Exports
* @template {Record<string, any>} Events
* @template {Record<string, any>} Slots
*
* @param {ComponentConstructorOptions<Props> & {
* 	component: ComponentType<SvelteComponent<Props, Events, Slots>> | Component<Props>;
* }} options
* @returns {SvelteComponent<Props, Events, Slots> & Exports}
*/
function createClassComponent(options) {
	return new Svelte4Component(options);
}
/**
* Support using the component as both a class and function during the transition period
* @typedef  {{new (o: ComponentConstructorOptions): SvelteComponent;(...args: Parameters<Component<Record<string, any>>>): ReturnType<Component<Record<string, any>, Record<string, any>>>;}} LegacyComponentType
*/
var Svelte4Component = class {
	/** @type {any} */
	#events;
	/** @type {Record<string, any>} */
	#instance;
	/**
	* @param {ComponentConstructorOptions & {
	*  component: any;
	* }} options
	*/
	constructor(options) {
		var sources = /* @__PURE__ */ new Map();
		/**
		* @param {string | symbol} key
		* @param {unknown} value
		*/
		var add_source = (key, value) => {
			var s = /* @__PURE__ */ mutable_source(value, false, false);
			sources.set(key, s);
			return s;
		};
		const props = new Proxy({
			...options.props || {},
			$$events: {}
		}, {
			get(target, prop) {
				return get$1(sources.get(prop) ?? add_source(prop, Reflect.get(target, prop)));
			},
			has(target, prop) {
				if (prop === LEGACY_PROPS) return true;
				get$1(sources.get(prop) ?? add_source(prop, Reflect.get(target, prop)));
				return Reflect.has(target, prop);
			},
			set(target, prop, value) {
				set(sources.get(prop) ?? add_source(prop, value), value);
				return Reflect.set(target, prop, value);
			}
		});
		const render_options = {
			target: options.target,
			anchor: options.anchor,
			props,
			context: options.context,
			intro: options.intro ?? false,
			recover: options.recover,
			transformError: options.transformError
		};
		this.#instance = options.hydrate ? hydrate(options.component, render_options) : mount(options.component, render_options);
		if (!options?.props?.$$host || options.sync === false) flushSync();
		this.#events = props.$$events;
		for (const key of Object.keys(this.#instance)) {
			if (key === "$set" || key === "$destroy" || key === "$on") continue;
			define_property(this, key, {
				get() {
					return this.#instance[key];
				},
				/** @param {any} value */
				set(value) {
					this.#instance[key] = value;
				},
				enumerable: true
			});
		}
		this.#instance.$set = (next) => {
			Object.assign(props, next);
		};
		this.#instance.$destroy = () => {
			unmount(this.#instance);
		};
	}
	/** @param {Record<string, any>} props */
	$set(props) {
		this.#instance.$set(props);
	}
	/**
	* @param {string} event
	* @param {(...args: any[]) => any} callback
	* @returns {any}
	*/
	$on(event, callback) {
		this.#events[event] = this.#events[event] || [];
		/** @param {any[]} args */
		const cb = (...args) => callback.call(this, ...args);
		this.#events[event].push(cb);
		return () => {
			this.#events[event] = this.#events[event].filter(
				/** @param {any} fn */
				(fn) => fn !== cb
			);
		};
	}
	$destroy() {
		this.#instance.$destroy();
	}
};
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dom/elements/custom-element.js
/**
* @typedef {Object} CustomElementPropDefinition
* @property {string} [attribute]
* @property {boolean} [reflect]
* @property {'String'|'Boolean'|'Number'|'Array'|'Object'} [type]
*/
/** @type {any} */
var SvelteElement;
if (typeof HTMLElement === "function") SvelteElement = class extends HTMLElement {
	/** The Svelte component constructor */
	$$ctor;
	/** Slots */
	$$s;
	/** @type {any} The Svelte component instance */
	$$c;
	/** Whether or not the custom element is connected */
	$$cn = false;
	/** @type {Record<string, any>} Component props data */
	$$d = {};
	/** `true` if currently in the process of reflecting component props back to attributes */
	$$r = false;
	/** @type {Record<string, CustomElementPropDefinition>} Props definition (name, reflected, type etc) */
	$$p_d = {};
	/** @type {Record<string, EventListenerOrEventListenerObject[]>} Event listeners */
	$$l = {};
	/** @type {Map<EventListenerOrEventListenerObject, Function>} Event listener unsubscribe functions */
	$$l_u = /* @__PURE__ */ new Map();
	/** @type {any} The managed render effect for reflecting attributes */
	$$me;
	/** @type {ShadowRoot | null} The ShadowRoot of the custom element */
	$$shadowRoot = null;
	/**
	* @param {*} $$componentCtor
	* @param {*} $$slots
	* @param {ShadowRootInit | undefined} shadow_root_init
	*/
	constructor($$componentCtor, $$slots, shadow_root_init) {
		super();
		this.$$ctor = $$componentCtor;
		this.$$s = $$slots;
		if (shadow_root_init) this.$$shadowRoot = this.attachShadow(shadow_root_init);
	}
	/**
	* @param {string} type
	* @param {EventListenerOrEventListenerObject} listener
	* @param {boolean | AddEventListenerOptions} [options]
	*/
	addEventListener(type, listener, options) {
		this.$$l[type] = this.$$l[type] || [];
		this.$$l[type].push(listener);
		if (this.$$c) {
			const unsub = this.$$c.$on(type, listener);
			this.$$l_u.set(listener, unsub);
		}
		super.addEventListener(type, listener, options);
	}
	/**
	* @param {string} type
	* @param {EventListenerOrEventListenerObject} listener
	* @param {boolean | AddEventListenerOptions} [options]
	*/
	removeEventListener(type, listener, options) {
		super.removeEventListener(type, listener, options);
		if (this.$$c) {
			const unsub = this.$$l_u.get(listener);
			if (unsub) {
				unsub();
				this.$$l_u.delete(listener);
			}
		}
	}
	async connectedCallback() {
		this.$$cn = true;
		if (!this.$$c) {
			await Promise.resolve();
			if (!this.$$cn || this.$$c) return;
			/** @param {string} name */
			function create_slot(name) {
				/**
				* @param {Element} anchor
				*/
				return (anchor) => {
					const slot = create_element("slot");
					if (name !== "default") slot.name = name;
					append(anchor, slot);
				};
			}
			/** @type {Record<string, any>} */
			const $$slots = {};
			const existing_slots = get_custom_elements_slots(this);
			for (const name of this.$$s) if (name in existing_slots) {
				if (name === "default" && !this.$$d.children) {
					this.$$d.children = create_slot(name);
					$$slots.default = true;
				} else $$slots[name] = create_slot(name);
			}
			for (const attribute of this.attributes) {
				const name = this.$$g_p(attribute.name);
				if (!(name in this.$$d)) this.$$d[name] = get_custom_element_value(name, attribute.value, this.$$p_d, "toProp");
			}
			for (const key in this.$$p_d) if (!(key in this.$$d) && this[key] !== void 0) {
				this.$$d[key] = this[key];
				delete this[key];
			}
			this.$$c = createClassComponent({
				component: this.$$ctor,
				target: this.$$shadowRoot || this,
				props: {
					...this.$$d,
					$$slots,
					$$host: this
				}
			});
			this.$$me = effect_root(() => {
				render_effect(() => {
					this.$$r = true;
					for (const key of object_keys(this.$$c)) {
						if (!this.$$p_d[key]?.reflect) continue;
						this.$$d[key] = this.$$c[key];
						const attribute_value = get_custom_element_value(key, this.$$d[key], this.$$p_d, "toAttribute");
						if (attribute_value == null) this.removeAttribute(this.$$p_d[key].attribute || key);
						else this.setAttribute(this.$$p_d[key].attribute || key, attribute_value);
					}
					this.$$r = false;
				});
			});
			for (const type in this.$$l) for (const listener of this.$$l[type]) {
				const unsub = this.$$c.$on(type, listener);
				this.$$l_u.set(listener, unsub);
			}
			this.$$l = {};
		}
	}
	/**
	* @param {string} attr
	* @param {string} _oldValue
	* @param {string} newValue
	*/
	attributeChangedCallback(attr, _oldValue, newValue) {
		if (this.$$r) return;
		attr = this.$$g_p(attr);
		this.$$d[attr] = get_custom_element_value(attr, newValue, this.$$p_d, "toProp");
		this.$$c?.$set({ [attr]: this.$$d[attr] });
	}
	disconnectedCallback() {
		this.$$cn = false;
		Promise.resolve().then(() => {
			if (!this.$$cn && this.$$c) {
				this.$$c.$destroy();
				this.$$me();
				this.$$c = void 0;
			}
		});
	}
	/**
	* @param {string} attribute_name
	*/
	$$g_p(attribute_name) {
		return object_keys(this.$$p_d).find((key) => this.$$p_d[key].attribute === attribute_name || !this.$$p_d[key].attribute && key.toLowerCase() === attribute_name) || attribute_name;
	}
};
/**
* @param {string} prop
* @param {any} value
* @param {Record<string, CustomElementPropDefinition>} props_definition
* @param {'toAttribute' | 'toProp'} [transform]
*/
function get_custom_element_value(prop, value, props_definition, transform) {
	const type = props_definition[prop]?.type;
	value = type === "Boolean" && typeof value !== "boolean" ? value != null : value;
	if (!transform || !props_definition[prop]) return value;
	else if (transform === "toAttribute") switch (type) {
		case "Object":
		case "Array": return value == null ? null : JSON.stringify(value);
		case "Boolean": return value ? "" : null;
		case "Number": return value == null ? null : value;
		default: return value;
	}
	else switch (type) {
		case "Object":
		case "Array": return value && JSON.parse(value);
		case "Boolean": return value;
		case "Number": return value != null ? +value : value;
		default: return value;
	}
}
/**
* @param {HTMLElement} element
*/
function get_custom_elements_slots(element) {
	/** @type {Record<string, true>} */
	const result = {};
	element.childNodes.forEach((node) => {
		result[node.slot || "default"] = true;
	});
	return result;
}
/**
* @internal
*
* Turn a Svelte component into a custom element.
* @param {any} Component  A Svelte component function
* @param {Record<string, CustomElementPropDefinition>} props_definition  The props to observe
* @param {string[]} slots  The slots to create
* @param {string[]} exports  Explicitly exported values, other than props
* @param {ShadowRootInit | undefined} shadow_root_init  Options passed to shadow DOM constructor
* @param {(ce: new () => HTMLElement) => new () => HTMLElement} [extend]
*/
function create_custom_element(Component, props_definition, slots, exports, shadow_root_init, extend) {
	let Class = class extends SvelteElement {
		constructor() {
			super(Component, slots, shadow_root_init);
			this.$$p_d = props_definition;
		}
		static get observedAttributes() {
			return object_keys(props_definition).map((key) => (props_definition[key].attribute || key).toLowerCase());
		}
	};
	object_keys(props_definition).forEach((prop) => {
		define_property(Class.prototype, prop, {
			get() {
				return this.$$c && prop in this.$$c ? this.$$c[prop] : this.$$d[prop];
			},
			set(value) {
				value = get_custom_element_value(prop, value, props_definition);
				this.$$d[prop] = value;
				var component = this.$$c;
				if (component) {
					if (get_descriptor(component, prop)?.get) component[prop] = value;
					else component.$set({ [prop]: value });
				}
			}
		});
	});
	exports.forEach((property) => {
		define_property(Class.prototype, property, { get() {
			return this.$$c?.[property];
		} });
	});
	if (extend) Class = extend(Class);
	Component.element = Class;
	return Class;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/dev/console-log.js
/**
* @param {string} method
* @param  {...any} objects
*/
function log_if_contains_state(method, ...objects) {
	untrack(() => {
		try {
			let has_state = false;
			const transformed = [];
			for (const obj of objects) if (obj && typeof obj === "object" && STATE_SYMBOL in obj) {
				transformed.push(snapshot(obj, true));
				has_state = true;
			} else transformed.push(obj);
			if (has_state) {
				console_log_state(method);
				console.log("%c[snapshot]", "color: grey", ...transformed);
			}
		} catch {}
	});
	return objects;
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/internal/client/hydratable.js
/**
* @template T
* @param {string} key
* @param {() => T} fn
* @returns {T}
*/
function hydratable(key, fn) {
	experimental_async_required("hydratable");
	if (hydrating) {
		const store = window.__svelte?.h;
		if (store?.has(key)) return store.get(key);
		if (dev_fallback_default) hydratable_missing_but_required(key);
		else hydratable_missing_but_expected(key);
	}
	return fn();
}
// node_modules/.pnpm/svelte@5.60.2/node_modules/svelte/src/index-client.js
/** @import { ComponentContext, ComponentContextLegacy } from '#client' */
/** @import { EventDispatcher } from './index.js' */
/** @import { NotFunction } from './internal/types.js' */
if (dev_fallback_default) {
	/**
	* @param {string} rune
	*/
	function throw_rune_error(rune) {
		if (!(rune in globalThis)) {
			/** @type {any} */
			let value;
			Object.defineProperty(globalThis, rune, {
				configurable: true,
				get: () => {
					if (value !== void 0) return value;
					rune_outside_svelte(rune);
				},
				set: (v) => {
					value = v;
				}
			});
		}
	}
	throw_rune_error("$state");
	throw_rune_error("$effect");
	throw_rune_error("$derived");
	throw_rune_error("$inspect");
	throw_rune_error("$props");
	throw_rune_error("$bindable");
}
/**
* Returns an [`AbortSignal`](https://developer.mozilla.org/en-US/docs/Web/API/AbortSignal) that aborts when the current [derived](https://svelte.dev/docs/svelte/$derived) or [effect](https://svelte.dev/docs/svelte/$effect) re-runs or is destroyed.
*
* Must be called while a derived or effect is running, before anything is awaited.
*
* ```svelte
* <script>
* 	import { getAbortSignal } from 'svelte';
*
* 	let { id } = $props();
*
* 	async function getData(id) {
* 		const response = await fetch(`/items/${id}`, {
* 			signal: getAbortSignal()
* 		});
*
* 		return await response.json();
* 	}
*
* 	const data = $derived(await getData(id));
* <\/script>
* ```
*/
function getAbortSignal() {
	if (active_reaction === null) get_abort_signal_outside_reaction();
	return get_abort_signal(active_reaction);
}
/**
* `onMount`, like [`$effect`](https://svelte.dev/docs/svelte/$effect), schedules a function to run as soon as the component has been mounted to the DOM.
* Unlike `$effect`, the provided function only runs once.
*
* It must be called during the component's initialisation (but doesn't need to live _inside_ the component;
* it can be called from an external module). If a function is returned _synchronously_ from `onMount`,
* it will be called when the component is unmounted.
*
* `onMount` functions do not run during [server-side rendering](https://svelte.dev/docs/svelte/svelte-server#render).
*
* @template T
* @param {() => NotFunction<T> | Promise<NotFunction<T>> | (() => any)} fn
* @returns {void}
*/
function onMount(fn) {
	if (component_context === null) lifecycle_outside_component("onMount");
	user_effect(() => {
		const cleanup = untrack(fn);
		if (typeof cleanup === "function") return cleanup;
	});
}
/**
* Schedules a callback to run immediately before the component is unmounted.
*
* Out of `onMount`, `beforeUpdate`, `afterUpdate` and `onDestroy`, this is the
* only one that runs inside a server-side component.
*
* @param {() => any} fn
* @returns {void}
*/
function onDestroy(fn) {
	if (component_context === null) lifecycle_outside_component("onDestroy");
	onMount(() => () => untrack(fn));
}
/**
* @template [T=any]
* @param {string} type
* @param {T} [detail]
* @param {any}params_0
* @returns {CustomEvent<T>}
*/
function create_custom_event(type, detail, { bubbles = false, cancelable = false } = {}) {
	return new CustomEvent(type, {
		detail,
		bubbles,
		cancelable
	});
}
/**
* Creates an event dispatcher that can be used to dispatch [component events](https://svelte.dev/docs/svelte/legacy-on#Component-events).
* Event dispatchers are functions that can take two arguments: `name` and `detail`.
*
* Component events created with `createEventDispatcher` create a
* [CustomEvent](https://developer.mozilla.org/en-US/docs/Web/API/CustomEvent).
* These events do not [bubble](https://developer.mozilla.org/en-US/docs/Learn/JavaScript/Building_blocks/Events#Event_bubbling_and_capture).
* The `detail` argument corresponds to the [CustomEvent.detail](https://developer.mozilla.org/en-US/docs/Web/API/CustomEvent/detail)
* property and can contain any type of data.
*
* The event dispatcher can be typed to narrow the allowed event names and the type of the `detail` argument:
* ```ts
* const dispatch = createEventDispatcher<{
*  loaded: null; // does not take a detail argument
*  change: string; // takes a detail argument of type string, which is required
*  optional: number | null; // takes an optional detail argument of type number
* }>();
* ```
*
* @deprecated Use callback props and/or the `$host()` rune instead — see [migration guide](https://svelte.dev/docs/svelte/v5-migration-guide#Event-changes-Component-events)
* @template {Record<string, any>} [EventMap = any]
* @returns {EventDispatcher<EventMap>}
*/
function createEventDispatcher() {
	const active_component_context = component_context;
	if (active_component_context === null) lifecycle_outside_component("createEventDispatcher");
	/**
	* @param [detail]
	* @param [options]
	*/
	return (type, detail, options) => {
		const events = active_component_context.s.$$events?.[type];
		if (events) {
			const callbacks = is_array(events) ? events.slice() : [events];
			const event = create_custom_event(type, detail, options);
			for (const fn of callbacks) fn.call(active_component_context.x, event);
			return !event.defaultPrevented;
		}
		return true;
	};
}
/**
* Schedules a callback to run immediately before the component is updated after any state change.
*
* The first time the callback runs will be before the initial `onMount`.
*
* In runes mode use `$effect.pre` instead.
*
* @deprecated Use [`$effect.pre`](https://svelte.dev/docs/svelte/$effect#$effect.pre) instead
* @param {() => void} fn
* @returns {void}
*/
function beforeUpdate(fn) {
	if (component_context === null) lifecycle_outside_component("beforeUpdate");
	if (component_context.l === null) lifecycle_legacy_only("beforeUpdate");
	init_update_callbacks(component_context).b.push(fn);
}
/**
* Schedules a callback to run immediately after the component has been updated.
*
* The first time the callback runs will be after the initial `onMount`.
*
* In runes mode use `$effect` instead.
*
* @deprecated Use [`$effect`](https://svelte.dev/docs/svelte/$effect) instead
* @param {() => void} fn
* @returns {void}
*/
function afterUpdate(fn) {
	if (component_context === null) lifecycle_outside_component("afterUpdate");
	if (component_context.l === null) lifecycle_legacy_only("afterUpdate");
	init_update_callbacks(component_context).a.push(fn);
}
/**
* Legacy-mode: Init callbacks object for onMount/beforeUpdate/afterUpdate
* @param {ComponentContext} context
*/
function init_update_callbacks(context) {
	var l = context.l;
	return l.u ??= {
		a: [],
		b: [],
		m: []
	};
}
export { bind_played as $, index as $t, init as A, delegated as An, action as At, bind_focused as B, snippet as Bt, store_unsub as C, from_svg as Cn, init_select as Ct, bubble_event as D, with_script as Dn, set_style as Dt, add_legacy_event_listener as E, text as En, set_selected as Et, stopPropagation as F, assign as Fn, transition as Ft, bind_prop as G, prevent_snippet_stringification as Gt, bind_this as H, wrap_snippet as Ht, trusted as I, assign_async as In, raf as It, bind_current_time as J, validate_void_dynamic_element as Jt, bind_online as K, validate_dynamic_element_tag as Kt, bind_window_scroll as L, createAttachmentKey as Ln, component as Lt, preventDefault as M, replay_events as Mn, head as Mt, self as N, add_locations as Nn, element as Nt, reactive_import as O, apply as On, set_class as Ot, stopImmediatePropagation as P, cleanup_styles as Pn, animation as Pt, bind_playback_rate as Q, each as Qt, bind_window_size as R, createRawSnippet as Rt, store_set as S, from_mathml as Sn, bind_select_value as St, update_store as T, props_id as Tn, set_default_select_value as Tt, bind_element_size as U, cross as Ut, bind_property as V, validate_snippet_renderer as Vt, bind_resize_observer as W, is_crossing as Wt, bind_muted as X, slot as Xt, bind_ended as Y, sanitize_slots as Yt, bind_paused as Z, html as Zt, invalidate_store as _, boundary as _n, set_custom_element_data as _t, onDestroy as a, await_block as an, bind_files as at, store_get as b, comment as bn, set_value as bt, log_if_contains_state as c, inspect as cn, bind_active_element as ct, legacy_rest_props as d, create_ownership_validator as dn, CLASS as dt, css_props as en, bind_ready_state as et, prop as f, hmr as fn, STYLE as ft, update_prop as g, unmount as gn, set_checked as gt, update_pre_prop as h, set_text as hn, set_attribute as ht, getAbortSignal as i, if_block as in, bind_checked as it, once as j, event as jn, append_styles as jt, update_legacy_props as k, delegate as kn, attach as kt, create_custom_element as l, check_target as ln, customizable_select as lt, spread_props as m, mount as mn, remove_input_defaults as mt, beforeUpdate as n, clsx as nn, bind_seeking as nt, onMount as o, validate_snippet_args as on, bind_group as ot, rest_props as p, hydrate as pn, attribute_effect as pt, bind_buffered as q, validate_store as qt, createEventDispatcher as r, key as rn, bind_volume as rt, hydratable as s, async as sn, bind_value as st, afterUpdate as t, attr as tn, bind_seekable as tt, validate_binding as u, legacy_api as un, selectedcontent as ut, mark_store_binding as v, pending$1 as vn, set_default_checked as vt, update_pre_store as w, from_tree as wn, select_option as wt, store_mutate as x, from_html as xn, set_xlink_attribute as xt, setup_stores as y, append as yn, set_default_value as yt, bind_content_editable as z, renderer_snippet as zt };
