import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { onDestroy } from "svelte";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'placement',
	'max',
	'closable',
	'actions',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<button type="button" class="wx-toast-action svelte-4hd43x"> </button>`);
var root_1 = $.from_html(`<button type="button" class="wx-toast-close svelte-4hd43x" aria-label="关闭通知" data-toast-close="">×</button>`);
var root_2 = $.from_html(`<div class="wx-toast svelte-4hd43x"><span class="wx-toast-message svelte-4hd43x"> </span> <!> <!></div>`);
var root_3 = $.from_html(`<section></section>`);

export default function Toast($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		placement = $.prop($$props, 'placement', 3, "top-end"),
		max = $.prop($$props, 'max', 3, 3),
		closable = $.prop($$props, 'closable', 3, true),
		rest = $.rest_props($$props, rest_excludes);

	/** 通知列表：字符串或 { id?, message, tone?, duration?, action? }。 */
	/** 出现位置：top/bottom + start/center/end。 */
	/** 最多同时显示几条。 */
	const normalized = $.derived(() => {
		if (!Array.isArray(items())) return [];

		const limit = Number.isFinite(max()) ? Math.max(0, Math.trunc(max())) : 3;
		const seen = new Set();

		return items().flatMap((entry, index) => {
			let id;
			let message;
			let tone = "info";
			let duration = 4000;
			let action;

			if (typeof entry === "string" && entry !== "") {
				message = entry;

				// 字符串项没有稳定 id：带 index，避免删除首项后后续项继承旧 id。
				id = `text-${index}-${message}`;
			} else if (typeof entry === "object" && entry !== null) {
				const record = entry;
				const rawMessage = record["message"];

				if (typeof rawMessage !== "string" || rawMessage === "") return [];

				message = rawMessage;

				const rawId = record["id"];

				id = typeof rawId === "string" && rawId !== "" ? rawId : `toast-${index}-${message}`;

				const rawTone = record["tone"];

				if (rawTone === "success" || rawTone === "warning" || rawTone === "danger") {
					tone = rawTone;
				}

				const rawDuration = record["duration"];

				if (typeof rawDuration === "number" && Number.isFinite(rawDuration)) {
					duration = Math.max(0, rawDuration);
				}

				const rawAction = record["action"];

				if (typeof rawAction === "string" && rawAction !== "") action = rawAction;
			} else {
				return [];
			}

			// 调用方重复 id 不能进 keyed each：给后来者加后缀。
			if (seen.has(id)) id = `${id}#${index}`;

			seen.add(id);

			return [
				{
					id,
					message,
					tone,
					duration,
					...action !== undefined ? { action } : {}
				}
			];
		});
	});

	const limit = $.derived(() => Number.isFinite(max()) ? Math.max(0, Math.trunc(max())) : 3);
	let dismissed = $.proxy({});
	const timers = new Map();

	function dismiss(entry) {
		dismissed[entry.id] = true;

		const timer = timers.get(entry.id);

		if (timer !== undefined) {
			clearTimeout(timer);
			timers.delete(entry.id);
		}

		$$props.actions?.close?.({ id: entry.id });
	}

	// items 里删掉/重新出现的 id：清掉旧的 dismissed，允许再次入队。
	$.user_effect(() => {
		const ids = new Set($.get(normalized).map((entry) => entry.id));

		for (const id of Object.keys(dismissed)) {
			if (!ids.has(id)) delete dismissed[id];
		}
	});

	$.user_effect(() => {
		const active = new Set($.get(visible).map((entry) => entry.id));

		for (const [id, timer] of timers) {
			if (active.has(id)) continue;

			clearTimeout(timer);
			timers.delete(id);
		}

		// 只给真正渲染出来的（队列前 max 条）起 timer；后面的等前一条消失再计时。
		for (const entry of $.get(visible)) {
			if (entry.duration === 0 || dismissed[entry.id] === true) continue;
			if (timers.has(entry.id)) continue;

			timers.set(entry.id, setTimeout(
				() => {
					timers.delete(entry.id);
					dismiss(entry);
				},
				entry.duration
			));
		}
	});

	onDestroy(() => {
		for (const timer of timers.values()) clearTimeout(timer);

		timers.clear();
	});

	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));
	const visible = $.derived(() => $.get(normalized).filter((entry) => dismissed[entry.id] !== true).slice(0, $.get(limit)));
	var section = root_3();

	$.attribute_effect(
		section,
		($0, $1) => ({
			...rest,
			class: 'wx-toast-stack',
			'data-placement': placement(),
			role: 'status',
			'aria-live': 'polite',
			style: $0,
			...$1
		}),
		[
			() => joinDeclarations(
				$.get(inlineStyle),
				boxStyleOf({
					width: $$props.width,
					height: $$props.height,
					minWidth: $$props.minWidth,
					minHeight: $$props.minHeight,
					maxWidth: $$props.maxWidth,
					maxHeight: $$props.maxHeight
				}),
				flexItemStyleOf({
					grow: $$props.grow,
					shrink: $$props.shrink,
					basis: $$props.basis,
					alignSelf: $$props.alignSelf,
					order: $$props.order,
					widthPercent: $$props.widthPercent,
					heightPercent: $$props.heightPercent
				})
			),
			() => accessibilityAttributes($$props.a11y)
		],
		void 0,
		void 0,
		'svelte-4hd43x'
	);

	$.each(section, 21, () => $.get(visible), (entry) => entry.id, ($$anchor, entry) => {
		var div = root_2();
		var span = $.child(div);
		var text = $.only_child(span, true);
		var node = $.sibling(span, 2);

		{
			var consequent = ($$anchor) => {
				var button = root();
				var text_1 = $.only_child(button, true);

				$.template_effect(() => $.set_text(text_1, $.get(entry).action));
				$.delegated('click', button, () => $$props.actions?.action?.({ id: $.get(entry).id }));
				$.append($$anchor, button);
			};

			$.if(node, ($$render) => {
				if ($.get(entry).action !== undefined) $$render(consequent);
			});
		}

		var node_1 = $.sibling(node, 2);

		{
			var consequent_1 = ($$anchor) => {
				var button_1 = root_1();

				$.delegated('click', button_1, () => dismiss($.get(entry)));
				$.append($$anchor, button_1);
			};

			$.if(node_1, ($$render) => {
				if (closable()) $$render(consequent_1);
			});
		}

		$.reset(div);

		$.template_effect(() => {
			$.set_attribute(div, 'data-tone', $.get(entry).tone);
			$.set_attribute(div, 'data-toast-id', $.get(entry).id);
			$.set_text(text, $.get(entry).message);
		});

		$.append($$anchor, div);
	});

	$.reset(section);
	$.append($$anchor, section);
	$.pop();
}

$.delegate(['click']);
