"""Collector regression: incomplete or duplicate measurements cannot look green."""
from dataclasses import replace
import unittest
from run import parse, summarize


def fixture():
    result = "\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured"
    batch = [f"{n},{r},{str(r % 2 == 0).lower()},{(r+1)*100},{(r+1)*50},{n*20},32,0"
             for n in (1,100,1000) for r in range(7)]
    sse = [f"{chunk},{r},{r%2 if chunk==64 else 1-r%2},2048,{4096//chunk},4096,{(r+1)*80}"
           for chunk in (64,4096) for r in range(7)]
    return parse("batch_preflight","\n".join(batch)+result)+parse("sse_throughput","\n".join(sse)+result)


class ReportTest(unittest.TestCase):
    def test_units_and_distribution(self):
        samples=fixture()
        self.assertEqual(len(samples),56)
        rows=summarize(samples)
        row=next(r for r in rows if r["variant"]=="buffered" and r["records"]==1000)
        self.assertEqual((row["median_ns"],row["mad_ns"],row["records_per_s"],row["bytes_per_s"]),
                         (400,200,2_500_000_000,50_000_000_000))
        self.assertEqual(len(rows),8)

    def test_rejects_incomplete_or_mislabeled_runs(self):
        samples=fixture()
        for altered in (samples[:-1], samples+[samples[-1]],
                        [replace(samples[0],elapsed_ns=0),*samples[1:]],
                        [replace(samples[0],position=1),*samples[1:]]):
            with self.subTest(), self.assertRaises(ValueError):
                summarize(altered)
        with self.assertRaises(ValueError):
            parse("sse_throughput","test result: ok. 0 passed;")
