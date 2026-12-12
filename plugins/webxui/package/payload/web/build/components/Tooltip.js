import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { resolveFloatingPosition } from "./floating.js";
import { focusableWithin } from "./focus.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'text',
	'placement',
	'delay',
	'trigger',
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

var root = $.from_html(`<span class="wx-tooltip-content svelte-1r37365" role="tooltip"> </span>`);
var root_1 = $.from_html(`<span><!> <!></span>`);

export default function Tooltip($$anchor, $$props) {
	$.push($$props, true);

	let nextId = 0;

	let text = $.prop($$props, 'text', 3, ""),
		placement = $.prop($$props, 'placement', 3, "top"),
		delay = $.prop($$props, 'delay', 3, 300),
		rest = $.rest_props($$props, rest_excludes);

	/** 提示文字；空字符串不显示。 */
	/** hover/focus 后延迟显示，默认 300ms。 */
	const tooltipId = `wx-tooltip-${++nextId}`;

	let triggerElement = $.state(void 0);
	let tooltipElement = $.state(void 0);
	let visible = $.state(false);
	let actualPlacement = $.state($.proxy(placement()));
	let top = $.state(0);
	let left = $.state(0);
	let timer = null;

	function schedule() {
		if (text() === "") return;

		clear();

		if (delay() <= 0) {
			$.set(visible, true);

			return;
		}

		timer = setTimeout(
			() => {
				timer = null;
				$.set(visible, true);
			},
			delay()
		);
	}

	function clear() {
		if (timer !== null) {
			clearTimeout(timer);
			timer = null;
		}
	}

	function hide() {
		clear();
		$.set(visible, false);
	}

	$.user_effect(() => {
		if (!$.get(visible) || $.get(triggerElement) === undefined || $.get(tooltipElement) === undefined) return;

		const triggerRect = $.get(triggerElement).getBoundingClientRect();
		const tooltipRect = $.get(tooltipElement).getBoundingClientRect();

		const position = resolveFloatingPosition(
			{
				top: triggerRect.top,
				left: triggerRect.left,
				width: triggerRect.width,
				height: triggerRect.height
			},
			{
				top: 0,
				left: 0,
				width: tooltipRect.width,
				height: tooltipRect.height
			},
			placement(),
			{ width: window.innerWidth, height: window.innerHeight }
		);

		$.set(actualPlacement, position.placement, true);
		$.set(top, position.top, true);
		$.set(left, position.left, true);
	});

	// aria-describedby 要落在真正可聚焦的触发元素上（snippet 内部），而不是外层 span。
	$.user_effect(() => {
		if ($.get(triggerElement) === undefined) return;

		const targets = focusableWithin($.get(triggerElement));

		if (targets.length === 0) $.get(triggerElement).setAttribute("aria-describedby", tooltipId);

		for (const target of targets) target.setAttribute("aria-describedby", tooltipId);

		return () => {
			$.get(triggerElement)?.removeAttribute("aria-describedby");

			for (const target of targets) target.removeAttribute("aria-describedby");
		};
	});

	$.user_effect(() => {
		if (!$.get(visible)) return;

		const onKeydown = (event) => {
			if (event.key === "Escape") hide();
		};

		window.addEventListener("keydown", onKeydown);

		return () => window.removeEventListener("keydown", onKeydown);
	});

	$.user_effect(() => () => clear());

	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));
	var span = root_1();

	var event_handler = (event) => {
		const next = event.relatedTarget;

		if (next instanceof Node && $.get(triggerElement)?.contains(next) === true) return;

		hide();
	};

	$.attribute_effect(
		span,
		($0, $1) => ({
			...rest,
			class: 'wx-tooltip',
			'data-placement': $.get(actualPlacement),
			onmouseenter: schedule,
			onmouseleave: hide,
			onfocusin: schedule,
			onfocusout: event_handler,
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
		'svelte-1r37365'
	);

	var node = $.child(span);

	$.snippet(node, () => $$props.trigger ?? $.noop);

	var node_1 = $.sibling(node, 2);

	{
		var consequent = ($$anchor) => {
			var span_1 = root();
			let styles;
			var text_1 = $.only_child(span_1, true);

			$.bind_this(span_1, ($$value) => $.set(tooltipElement, $$value), () => $.get(tooltipElement));

			$.template_effect(() => {
				$.set_attribute(span_1, 'id', tooltipId);
				$.set_attribute(span_1, 'data-visible', $.get(visible));
				$.set_attribute(span_1, 'data-placement', $.get(actualPlacement));
				styles = $.set_style(span_1, '', styles, { top: `${$.get(top)}px`, left: `${$.get(left)}px` });
				$.set_text(text_1, text());
			});

			$.append($$anchor, span_1);
		};

		$.if(node_1, ($$render) => {
			if (text() !== "") $$render(consequent);
		});
	}

	$.reset(span);
	$.bind_this(span, ($$value) => $.set(triggerElement, $$value), () => $.get(triggerElement));
	$.append($$anchor, span);
	$.pop();
}
