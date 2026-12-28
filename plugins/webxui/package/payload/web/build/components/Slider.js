import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'min',
	'max',
	'step',
	'label',
	'disabled',
	'range',
	'marks',
	'vertical',
	'unit',
	'precision',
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

var root = $.from_html(`<span class="wx-slider-head svelte-1t8gxoh"><span class="wx-slider-label"> </span> <span class="wx-slider-value svelte-1t8gxoh" data-slider-value=""> </span></span>`);
var root_1 = $.from_html(`<div><input class="wx-slider-input svelte-1t8gxoh" type="range"/> <input class="wx-slider-input svelte-1t8gxoh" type="range"/></div>`);
var root_2 = $.from_html(`<input class="wx-slider-input svelte-1t8gxoh" type="range"/>`);
var root_3 = $.from_html(`<span><span class="wx-slider-mark-label"> </span></span>`);
var root_4 = $.from_html(`<div class="wx-slider-marks svelte-1t8gxoh" aria-hidden="true"></div>`);
var root_5 = $.from_html(`<div><!> <div class="wx-slider-body svelte-1t8gxoh"><!> <!></div></div>`);

export default function Slider($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, 0),
		min = $.prop($$props, 'min', 3, 0),
		max = $.prop($$props, 'max', 3, 100),
		step = $.prop($$props, 'step', 3, 1),
		disabled = $.prop($$props, 'disabled', 3, false),
		range = $.prop($$props, 'range', 3, false),
		marks = $.prop($$props, 'marks', 19, () => []),
		vertical = $.prop($$props, 'vertical', 3, false),
		unit = $.prop($$props, 'unit', 3, ""),
		rest = $.rest_props($$props, rest_excludes);

	/** 当前值；range 模式是 `[起点, 终点]`，其余是 number。 */
	/** 双滑块区间；value 为数组时自动开启。 */
	/** 刻度：`number[]` 或 `{ value, label? }[]`。 */
	/** 竖向滑块（仍可用键盘）。 */
	/** 显示值后缀，例如 `%`、`px`。 */
	/** 显示值的小数位（0–6）；不填按原值显示。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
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
	));

	const lower = $.derived(() => Number.isFinite(min()) ? min() : 0);
	const upper = $.derived(() => Number.isFinite(max()) && max() > $.get(lower) ? max() : $.get(lower) + 100);

	function clamp(input, fallback) {
		if (!Number.isFinite(input)) return fallback;

		return Math.min($.get(upper), Math.max($.get(lower), input));
	}

	const isRange = $.derived(() => range() || Array.isArray(value()));
	const single = $.derived(() => clamp(Number(value()), $.get(lower)));

	const pair = $.derived(() => {
		if (!Array.isArray(value())) {
			// range 但 value 仍是标量：先按 [value, value] 显示，首次拖动才写回数组。
			return [$.get(single), $.get(single)];
		}

		const first = clamp(Number(value()[0]), $.get(lower));
		const second = clamp(Number(value()[1]), $.get(upper));

		return first <= second ? [first, second] : [second, first];
	});

	const markList = $.derived(() => {
		if (!Array.isArray(marks())) return [];

		return marks().flatMap((entry) => {
			const record = typeof entry === "object" && entry !== null ? entry : null;
			const raw = record === null ? entry : record.value;
			const numeric = Number(raw);

			if (!Number.isFinite(numeric)) return [];

			const at = Math.min($.get(upper), Math.max($.get(lower), numeric));
			const text = record !== null && typeof record.label === "string" ? record.label : String(at);

			return [{ value: at, label: text }];
		});
	});

	function percent(at) {
		return $.get(upper) === $.get(lower)
			? 0
			: (at - $.get(lower)) / ($.get(upper) - $.get(lower)) * 100;
	}

	function commitSingle(next) {
		const numeric = clamp(next, $.get(lower));

		value(numeric);
		$$props.actions?.change?.({ value: numeric });
	}

	function commitRange(nextLow, nextHigh) {
		const first = clamp(nextLow, $.get(lower));
		const second = clamp(nextHigh, $.get(upper));
		const next = first <= second ? [first, second] : [second, first];

		value(next);
		$$props.actions?.change?.({ value: next });
	}

	const decimals = $.derived(() => $$props.precision !== undefined && Number.isFinite($$props.precision)
		? Math.min(6, Math.max(0, Math.trunc($$props.precision)))
		: undefined);

	function formatValue(input) {
		const text = $.get(decimals) === undefined ? String(input) : input.toFixed($.get(decimals));

		return unit() === "" ? text : `${text}${unit()}`;
	}

	const valueText = $.derived(() => $.get(isRange)
		? `${formatValue($.get(pair)[0])} – ${formatValue($.get(pair)[1])}`
		: formatValue($.get(single)));

	var div = root_5();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-slider',
			'data-slider-precision': $$props.precision,
			'data-slider-unit': unit(),
			style: $.get(inlineStyle),
			...$0,
			[$.CLASS]: { 'is-disabled': disabled(), 'is-vertical': vertical() }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1t8gxoh'
	);

	var node = $.child(div);

	{
		var consequent = ($$anchor) => {
			var span = root();
			var span_1 = $.child(span);
			var text_1 = $.only_child(span_1, true);
			var span_2 = $.sibling(span_1, 2);
			var text_2 = $.only_child(span_2, true);

			$.reset(span);

			$.template_effect(() => {
				$.set_text(text_1, $$props.label);
				$.set_text(text_2, $.get(valueText));
			});

			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent);
		});
	}

	var div_1 = $.sibling(node, 2);
	var node_1 = $.child(div_1);

	{
		var consequent_1 = ($$anchor) => {
			var div_2 = root_1();
			let classes;
			var input_1 = $.child(div_2);

			$.remove_input_defaults(input_1);

			var input_2 = $.sibling(input_1, 2);

			$.remove_input_defaults(input_2);
			$.reset(div_2);

			$.template_effect(() => {
				classes = $.set_class(div_2, 1, 'wx-slider-range svelte-1t8gxoh', null, classes, { 'is-vertical': vertical() });
				$.set_attribute(input_1, 'aria-label', `${$$props.label ?? '滑块' ?? ''} 下限`);
				$.set_attribute(input_1, 'min', min());
				$.set_attribute(input_1, 'max', max());
				$.set_attribute(input_1, 'step', step());
				input_1.disabled = disabled();
				$.set_value(input_1, $.get(pair)[0]);
				$.set_attribute(input_2, 'aria-label', `${$$props.label ?? '滑块' ?? ''} 上限`);
				$.set_attribute(input_2, 'min', min());
				$.set_attribute(input_2, 'max', max());
				$.set_attribute(input_2, 'step', step());
				input_2.disabled = disabled();
				$.set_value(input_2, $.get(pair)[1]);
			});

			$.delegated('input', input_1, (event) => commitRange(Number(event.currentTarget.value), $.get(pair)[1]));
			$.delegated('input', input_2, (event) => commitRange($.get(pair)[0], Number(event.currentTarget.value)));
			$.append($$anchor, div_2);
		};

		var alternate = ($$anchor) => {
			var input_3 = root_2();

			$.remove_input_defaults(input_3);

			$.template_effect(() => {
				$.set_attribute(input_3, 'aria-label', $$props.label ?? "滑块");
				$.set_attribute(input_3, 'min', min());
				$.set_attribute(input_3, 'max', max());
				$.set_attribute(input_3, 'step', step());
				input_3.disabled = disabled();
				$.set_value(input_3, $.get(single));
			});

			$.delegated('input', input_3, (event) => commitSingle(Number(event.currentTarget.value)));
			$.append($$anchor, input_3);
		};

		$.if(node_1, ($$render) => {
			if ($.get(isRange)) $$render(consequent_1); else $$render(alternate, -1);
		});
	}

	var node_2 = $.sibling(node_1, 2);

	{
		var consequent_2 = ($$anchor) => {
			var div_3 = root_4();

			$.each(div_3, 21, () => $.get(markList), $.index, ($$anchor, mark) => {
				var span_3 = root_3();
				let classes_1;
				let styles;
				var span_4 = $.child(span_3);
				var text_3 = $.only_child(span_4, true);

				$.reset(span_3);

				$.template_effect(
					($0, $1) => {
						classes_1 = $.set_class(span_3, 1, 'wx-slider-mark svelte-1t8gxoh', null, classes_1, {
							'is-active': $.get(isRange)
								? $.get(mark).value >= $.get(pair)[0] && $.get(mark).value <= $.get(pair)[1]
								: $.get(mark).value === $.get(single)
						});

						styles = $.set_style(span_3, '', styles, { left: $0, bottom: $1 });
						$.set_text(text_3, $.get(mark).label);
					},
					[
						() => vertical() ? undefined : `${percent($.get(mark).value)}%`,
						() => vertical() ? `${percent($.get(mark).value)}%` : undefined
					]
				);

				$.append($$anchor, span_3);
			});

			$.reset(div_3);
			$.append($$anchor, div_3);
		};

		$.if(node_2, ($$render) => {
			if ($.get(markList).length > 0) $$render(consequent_2);
		});
	}

	$.reset(div_1);
	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['input']);
